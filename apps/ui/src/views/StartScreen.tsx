import type { ReactNode } from "react";
import type { Failure, ProjectSummary } from "../bindings";
import { CodexFolderQuestion } from "./CodexFolder";
import { FailureNotice } from "./FailureNotice";

/**
 * The start screen, like Word's: recent projects, each with its Working Document and when it was edited; New project
 * (S164). The first launch asks here where the Codex's folder goes (S058).
 */
export function StartScreen({
  projects,
  failure,
  onOpen,
  onNew,
  onSettings,
  version,
  recovery,
}: {
  version?: string;
  /** The recovery code's entry, where the core says to offer it (S107): under the failure it mends. */
  recovery?: ReactNode;
  projects: ProjectSummary[];
  failure: Failure | null;
  onOpen: (id: string) => void;
  onNew: () => void;
  onSettings: () => void;
}) {
  return (
    <div className="start">
      <nav className="start-side" aria-label="Start">
        <h1 className="brand">Causal Companion</h1>
        <button type="button" className="primary" onClick={onNew}>
          New project…
        </button>
        <button type="button" className="quiet" onClick={onSettings}>
          Settings
        </button>
        <span className="muted small start-version">{version ? `Version ${version}` : null}</span>
      </nav>
      <main className="start-main" aria-label="Recent projects">
        <h2>Recent projects</h2>
        {failure ? <FailureNotice failure={failure} /> : null}
        {recovery}
        <CodexFolderQuestion />
        {projects.length === 0 && !failure ? <p className="empty">No projects yet. Make one to start.</p> : null}
        <ul className="project-cards">
          {projects.map((p) => (
            <li key={p.id}>
              <button type="button" className="project-card" onClick={() => onOpen(p.id)}>
                <span className="card-name">
                  {p.name}
                  {p.private ? <span className="badge-private">Private</span> : null}
                </span>
                <span className="card-line">{p.workingDocument ? `Working Document: ${p.workingDocument}` : "No Working Document"}</span>
                <span className="card-line muted">
                  {p.unavailable
                    ? p.unavailable
                    : [
                        p.documents === 1 ? "1 document" : `${p.documents} documents`,
                        p.edited ? `edited ${p.edited}` : p.mappedOn ? `mapped ${p.mappedOn}` : p.mapped ? null : "not mapped yet",
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                </span>
              </button>
            </li>
          ))}
          <li>
            <button type="button" className="project-card new" onClick={onNew}>
              + New project…
            </button>
          </li>
        </ul>
      </main>
    </div>
  );
}
