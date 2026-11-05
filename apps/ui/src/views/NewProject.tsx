import { useState, type FormEvent } from "react";
import { commands, type Failure, type ProjectSummary } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** The new project form: a name and a folder's full path. The core checks both and says what is wrong. */
export function NewProject({ onCreated, onCancel }: { onCreated: (p: ProjectSummary) => void; onCancel: () => void }) {
  const [name, setName] = useState("");
  const [folder, setFolder] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setFailure(null);
    commands
      .newProject(name, folder)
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
