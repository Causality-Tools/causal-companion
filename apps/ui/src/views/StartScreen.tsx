import type { ReactNode } from "react";
import type { Failure, ProjectSummary, StartSkillView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { SettingsCog } from "./SettingsPage";

/**
 * The start screen, like Word's: recent projects, each with its Working Document and when it was edited; New project
 * (S164). The first launch asks here where the Wiki's folder goes (S058).
 */
export function StartScreen({
  projects,
  failure,
  onOpen,
  onNew,
  onSettings,
  version,
  recovery,
  starts = [],
  onStart,
  ready,
}: {
  /** What the app still needs before it can work (S422), first on the screen. */
  ready?: ReactNode;
  /** The skills a piece of work starts from (S224): each makes a project from a folder, the skill started. */
  starts?: StartSkillView[];
  onStart?: (skill: StartSkillView) => void;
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
        <span className="start-foot">
          <SettingsCog onOpen={onSettings} />
          <span className="muted small start-version">{version ? `Version ${version}` : null}</span>
        </span>
      </nav>
      <main className="start-main" aria-label="Recent projects">
        {ready}
        {starts.length > 0 && onStart ? (
          <section className="start-something" aria-label="Start something">
            <h2>Start something</h2>
            <ul className="project-cards">
              {starts.map((s) => (
                <li key={s.name}>
                  <button type="button" className="project-card start-card" onClick={() => onStart(s)}>
                    <span className="card-name">{s.words}</span>
                    <span className="card-line muted">{s.description}</span>
                    <span className="card-line muted small">
                      {s.kind.words}
                      {s.kind.checked ? ", source-checked" : ", not source-checked"} ·{" "}
                      {s.kind.key === "edit" ? "choose its folder, then the document" : "choose its folder"}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        ) : null}
        <h2>Recent projects</h2>
        {failure ? <FailureNotice failure={failure} /> : null}
        {recovery}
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
