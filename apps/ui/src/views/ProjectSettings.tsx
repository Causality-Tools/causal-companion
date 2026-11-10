import { useState } from "react";
import { commands, type Failure, type ProjectSummary } from "../bindings";
import { ExtractionBudget } from "./ExtractionBudget";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { ProjectSavedReplies } from "./SavedReplies";
import { Sources } from "./Sources";

/**
 * A project's settings: whether it is Shared (the default) or Private. Choosing the other says, in the core's
 * words, what changes, and saves only on the person's yes (S156). Then its sources, its extraction budget
 * (S047) and its saved replies.
 */
export function ProjectSettings({
  project,
  projects,
  onSaved,
}: {
  project: ProjectSummary;
  projects: ProjectSummary[];
  onSaved: (p: ProjectSummary) => void;
}) {
  // The choice waiting for a yes, with the core's words for what it changes.
  const [pending, setPending] = useState<{ private: boolean; words: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  // Counts budgets saved, so Sources reads again which files wait.
  const [budgets, setBudgets] = useState(0);

  const choose = (wantPrivate: boolean) => {
    setFailure(null);
    if (wantPrivate === project.private) {
      setPending(null);
      return;
    }
    commands
      .sharingWords(project.id, wantPrivate)
      .then((r) => (r.status === "ok" ? setPending({ private: wantPrivate, words: r.data }) : setFailure(r.error)))
      .catch((err: unknown) => setFailure(notAnswering("What would change could not be read", err)));
  };

  const save = () => {
    if (!pending) return;
    setBusy(true);
    commands
      .setSharing(project.id, pending.private)
      .then((r) => {
        if (r.status === "ok") {
          setPending(null);
          onSaved(r.data);
        } else setFailure(r.error);
      })
      .catch((err: unknown) => setFailure(notAnswering("The change could not be saved; nothing changed", err)))
      .finally(() => setBusy(false));
  };

  const shown = pending ? pending.private : project.private;
  return (
    <section className="project-settings" aria-label={`Settings of ${project.name}`}>
      <h2 className="side-heading">{project.name}</h2>
      <fieldset className="sharing">
        <legend>Sharing</legend>
        <label>
          <input type="radio" name="sharing" checked={!shown} onChange={() => choose(false)} />
          Shared: its work serves your other projects, so nothing is done twice
        </label>
        <label>
          <input type="radio" name="sharing" checked={shown} onChange={() => choose(true)} />
          Private: kept apart, read only by this computer and the hosts you trust with Private
        </label>
      </fieldset>
      {pending ? (
        <div className="sharing-change" role="alertdialog" aria-label="What changes">
          <p>{pending.words}</p>
          <div className="form-buttons">
            <button type="button" disabled={busy} onClick={save}>
              {busy ? "Saving…" : pending.private ? "Make it Private" : "Make it Shared"}
            </button>
            <button type="button" disabled={busy} onClick={() => setPending(null)}>
              Cancel
            </button>
          </div>
        </div>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
      <Sources project={project} projects={projects} refresh={budgets} />
      <ExtractionBudget key={project.id} project={project.id} onSaved={() => setBudgets((n) => n + 1)} />
      <ProjectSavedReplies key={String(project.private)} project={project.id} name={project.name} />
    </section>
  );
}
