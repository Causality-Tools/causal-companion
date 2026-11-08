import { useState, type FormEvent } from "react";
import { commands, type Failure, type ProjectSummary } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** "13 documents", or "not mapped yet", for beside a project the new one may draw on. */
function state(p: ProjectSummary): string {
  const level = p.private ? "Private" : "Shared";
  if (!p.mapped) return `${level} · not mapped yet`;
  const docs = p.documents === 1 ? "1 document" : `${p.documents} documents`;
  return p.mappedOn ? `${level} · ${docs} · mapped ${p.mappedOn}` : `${level} · ${docs}`;
}

/**
 * The new project form: a name and a folder's full path, whether it is Private, and the person's other projects it
 * may also draw on (S157). The core checks the name and folder and says what is wrong. Ticking a Private project
 * for a project that is not Private says first what that changes.
 */
export function NewProject({
  projects = [],
  onCreated,
  onCancel,
}: {
  projects?: ProjectSummary[];
  onCreated: (p: ProjectSummary) => void;
  onCancel: () => void;
}) {
  const [name, setName] = useState("");
  const [folder, setFolder] = useState("");
  const [isPrivate, setPrivate] = useState(false);
  const [drawOn, setDrawOn] = useState<string[]>([]);
  // A Private project ticked for a project that is not Private, waiting for the person's yes.
  const [asking, setAsking] = useState<ProjectSummary | null>(null);

  const tick = (p: ProjectSummary, on: boolean) => {
    if (!on) return setDrawOn((d) => d.filter((id) => id !== p.id));
    if (p.private && !isPrivate) return setAsking(p);
    setDrawOn((d) => [...d, p.id]);
  };
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setFailure(null);
    commands
      .newProject(name, folder, isPrivate, drawOn)
      .then((r) => (r.status === "ok" ? onCreated(r.data) : setFailure(r.error)))
      .catch((err: unknown) => setFailure(notAnswering("The project could not be made", err)))
      .finally(() => setBusy(false));
  };

  return (
    <form className="new-project" aria-label="New project" onSubmit={submit}>
      <label>
        Name
        <input value={name} onChange={(e) => setName(e.target.value)} required />
      </label>
      <label>
        Folder
        <input value={folder} onChange={(e) => setFolder(e.target.value)} placeholder="/Users/you/Documents/a-folder" required />
      </label>
      <p className="muted">Type the folder's full path. Choosing it in a dialog comes later.</p>
      <label className="check">
        <input type="checkbox" checked={isPrivate} onChange={(e) => setPrivate(e.target.checked)} />
        Private
      </label>
      <p className="muted">
        {isPrivate
          ? "Kept apart: only this computer and the hosts you trust with Private read it, and nothing it saves or learns leaves it."
          : "Shared, as every project is unless you make it Private: its work serves your other projects, so nothing is done twice."}
      </p>
      {projects.length > 0 ? (
        <fieldset className="draw-on">
          <legend>Also draw on</legend>
          <p className="muted">It can also read projects you have already mapped, without mapping them again.</p>
          {projects.map((p) => (
            <label key={p.id} className="check">
              <input type="checkbox" checked={drawOn.includes(p.id)} onChange={(e) => tick(p, e.target.checked)} />
              {p.name} <span className="muted">{state(p)}</span>
            </label>
          ))}
          {asking ? (
            <div className="sharing-change" role="alertdialog" aria-label="Drawing on a Private project">
              <p>
                {asking.name} is Private. Answers in {name.trim() || "this project"} that use it become Private too: only this
                computer and hosts you trust with Private will read them.
              </p>
              <div className="form-buttons">
                <button
                  type="button"
                  onClick={() => {
                    setDrawOn((d) => [...d, asking.id]);
                    setAsking(null);
                  }}
                >
                  Add it anyway
                </button>
                <button type="button" onClick={() => setAsking(null)}>
                  Cancel
                </button>
              </div>
            </div>
          ) : null}
        </fieldset>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
      <div className="form-buttons">
        <button type="submit" disabled={busy}>
          {busy ? "Making it…" : "Make the project"}
        </button>
        <button type="button" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}
