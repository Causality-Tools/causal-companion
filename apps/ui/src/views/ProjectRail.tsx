import type { ProjectSummary } from "../bindings";

export type ProjectRailProps = {
  projects: ProjectSummary[];
  selectedId: string | null;
  onSelect: (id: string) => void;
};

/** The rail's list of projects, the selected one marked. */
export function ProjectRail({ projects, selectedId, onSelect }: ProjectRailProps) {
  if (projects.length === 0) return <p className="empty">No projects yet</p>;
  return (
    <section className="projects" aria-label="Projects">
      <h2 className="rail-heading">Projects</h2>
      <ul className="project-list">
        {projects.map((p) => (
          <li key={p.id}>
            <button
              type="button"
              className={p.id === selectedId ? "project selected" : "project"}
              aria-current={p.id === selectedId ? "true" : undefined}
              onClick={() => onSelect(p.id)}
            >
              <span className="project-name">
                {p.name}
                {p.private ? <span className="project-private"> · Private</span> : null}
              </span>
              <span className="project-meta">
                {p.unavailable
                  ? p.unavailable
                  : `${p.documents === 1 ? "1 document" : `${p.documents} documents`}${p.mapped ? "" : " · not mapped yet"}`}
              </span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
