import { useEffect, useRef, useState, type KeyboardEvent as RailKey, type ReactNode } from "react";
import { SettingsSections, type SettingsGroup } from "./SettingsWindow";

type TabId = "project" | SettingsGroup;

/** The app's groups of settings, in the order of the rail. */
const APP_TABS: { id: SettingsGroup; name: string }[] = [
  { id: "general", name: "General" },
  { id: "models", name: "Models" },
  { id: "network", name: "Network" },
  { id: "harness", name: "Harness" },
  { id: "add-ons", name: "Add-ons" },
  { id: "security", name: "Security" },
  { id: "help", name: "Help" },
  { id: "about", name: "About" },
];

/**
 * Settings as a page that takes over the window (S277), opened from the cog at the bottom left and by ⌘,: a
 * rail of tabs down the left, the open project's settings first and then the app's in groups, and the chosen
 * tab's settings beside it. A tab once opened keeps what was typed in it while another is looked at. Back,
 * Escape and ⌘, again leave the page; the project behind it stays as it was, a run or a map going on.
 */
export function SettingsPage({
  onClose,
  project,
  at,
}: {
  onClose: () => void;
  project?: { name: string; settings: ReactNode } | null;
  /** The group to open at, where what opened the page is about one (S422). */
  at?: SettingsGroup;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const tabs: { id: TabId; name: string; heading: string }[] = [
    ...(project ? [{ id: "project" as const, name: "This project", heading: `This project: ${project.name}` }] : []),
    ...APP_TABS.map((t) => ({ ...t, heading: t.name })),
  ];
  const [chosen, setChosen] = useState<TabId>(at ?? (project ? "project" : "general"));
  const active = tabs.some((t) => t.id === chosen) ? chosen : "general";
  const [opened, setOpened] = useState<TabId[]>([active]);
  const scroll = useRef<HTMLDivElement>(null);
  const open = (id: TabId) => {
    setChosen(id);
    setOpened((before) => (before.includes(id) ? before : [...before, id]));
    if (scroll.current) scroll.current.scrollTop = 0;
  };
  // The arrow keys move along the rail, as in any list of tabs.
  const onRailKey = (e: RailKey) => {
    const at = tabs.findIndex((t) => t.id === active);
    const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: tabs.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    const next = tabs[(to + tabs.length) % tabs.length];
    open(next.id);
    document.getElementById(`settings-tab-${next.id}`)?.focus();
  };

  return (
    <div className="settings-page" role="region" aria-label="Settings">
      <header className="settings-page-head">
        <button type="button" className="back" onClick={onClose}>
          ← Back
        </button>
        <h1>Settings</h1>
      </header>
      <div className="settings-page-main">
        <div className="settings-rail" role="tablist" aria-label="Settings" aria-orientation="vertical" onKeyDown={onRailKey}>
          {tabs.map((t) => (
            <button
              key={t.id}
              type="button"
              role="tab"
              id={`settings-tab-${t.id}`}
              className={t.id === "project" ? "of-project" : undefined}
              title={t.id === "project" ? t.heading : undefined}
              aria-selected={t.id === active}
              aria-controls={`settings-panel-${t.id}`}
              tabIndex={t.id === active ? 0 : -1}
              onClick={() => open(t.id)}
            >
              {t.name}
            </button>
          ))}
        </div>
        <div className="settings-page-scroll" ref={scroll}>
          {tabs
            .filter((t) => t.id === active || opened.includes(t.id))
            .map((t) => (
              <section key={t.id} className="settings-part" role="tabpanel" id={`settings-panel-${t.id}`} aria-labelledby={`settings-tab-${t.id}`} hidden={t.id !== active}>
                <h2>{t.heading}</h2>
                {t.id === "project" ? project?.settings : <SettingsSections group={t.id} seen={t.id === active} />}
              </section>
            ))}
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
