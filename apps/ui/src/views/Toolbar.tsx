import { useEffect, useRef, useState } from "react";
import type { ProjectSummary } from "../bindings";

export type DocState = { name: string; unsaved: boolean } | null;

/**
 * The toolbar (S164): the project switcher, whose menu holds the projects, New project…, Project settings…,
 * Memory… (S100) and Close project; the Working Document's name and whether it is saved; the panes' toggles; Open in Word; Settings.
 */
export function Toolbar({
  project,
  projects,
  doc,
  projectOpen,
  companionOpen,
  onSwitch,
  onNew,
  onProjectSettings,
  onMemory,
  onCloseProject,
  onToggleProject,
  onToggleCompanion,
  onOpenInWord,
  onSettings,
}: {
  project: ProjectSummary;
  projects: ProjectSummary[];
  doc: DocState;
  projectOpen: boolean;
  companionOpen: boolean;
  onSwitch: (id: string) => void;
  onNew: () => void;
  onProjectSettings: () => void;
  onMemory: () => void;
  onCloseProject: () => void;
  onToggleProject: () => void;
  onToggleCompanion: () => void;
  onOpenInWord: () => void;
  onSettings: () => void;
}) {
  const [menu, setMenu] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!menu) return;
    const away = (e: MouseEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) setMenu(false);
    };
    window.addEventListener("mousedown", away);
    return () => window.removeEventListener("mousedown", away);
  }, [menu]);
  const pick = (f: () => void) => () => {
    setMenu(false);
    f();
  };
  return (
    <header className="toolbar" aria-label="Toolbar">
      <div className="switcher" ref={box}>
        <button type="button" className="switcher-button" aria-haspopup="menu" aria-expanded={menu} onClick={() => setMenu(!menu)}>
          {project.name} ▾
        </button>
        {menu ? (
          <div className="switcher-menu" role="menu" aria-label="Projects">
            {projects.map((p) => (
              <button
                key={p.id}
                type="button"
                role="menuitemradio"
                aria-checked={p.id === project.id}
                className={p.id === project.id ? "menu-item current" : "menu-item"}
                onClick={pick(() => onSwitch(p.id))}
              >
                {p.name}
                {p.private ? <span className="muted"> · Private</span> : null}
                {p.unavailable ? <span className="muted"> · {p.unavailable}</span> : null}
              </button>
            ))}
            <hr />
            <button type="button" role="menuitem" className="menu-item" onClick={pick(onNew)}>
              New project…
            </button>
            <button type="button" role="menuitem" className="menu-item" onClick={pick(onProjectSettings)}>
              Project settings…
            </button>
            <button type="button" role="menuitem" className="menu-item" onClick={pick(onMemory)}>
              Memory…
            </button>
            <button type="button" role="menuitem" className="menu-item" onClick={pick(onCloseProject)}>
              Close project
            </button>
          </div>
        ) : null}
      </div>
      <div className="toolbar-doc">
        {doc ? (
          <>
            <span className="muted">Working Document</span> <strong>{doc.name}</strong>{" "}
            <span className={doc.unsaved ? "save-badge unsaved" : "save-badge"}>{doc.unsaved ? "Unsaved changes" : "Saved"}</span>
          </>
        ) : (
          <span className="muted">No Working Document</span>
        )}
      </div>
      <div className="toolbar-actions">
        <button type="button" className="toggle" aria-pressed={projectOpen} onClick={onToggleProject}>
          Project
        </button>
        <button type="button" className="toggle" aria-pressed={companionOpen} onClick={onToggleCompanion}>
          Companion
        </button>
        {doc ? (
          <button type="button" onClick={onOpenInWord}>
            Open in Word
          </button>
        ) : null}
        <button type="button" onClick={onSettings} aria-keyshortcuts="Meta+Comma">
          Settings
        </button>
      </div>
    </header>
  );
}
