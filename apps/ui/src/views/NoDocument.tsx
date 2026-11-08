import { useState, type FormEvent } from "react";
import { commands, type Failure, type WorkingDocumentView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * "Choose or create a Working Document", in the centre of a project without one, or whose document cannot be
 * opened (S164). Choosing opens the system's file dialog at the Working Folder, then the backup warning; creating
 * makes a blank one, or a copy of a Word file chosen in the dialog (S162).
 */
export function NoDocument({
  project,
  problem,
  onChosen,
}: {
  project: string;
  /** Why the Working Document it has cannot be opened, when it cannot. */
  problem?: Failure | null;
  onChosen: (d: WorkingDocumentView | null) => void;
}) {
  const [name, setName] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);
  const said = (r: { status: "ok"; data: WorkingDocumentView | null } | { status: "error"; error: Failure }) =>
    r.status === "ok" ? onChosen(r.data) : setFailure(r.error);
  const choose = () => {
    setFailure(null);
    commands
      .chooseWorkingDocument(project)
      .then(said)
      .catch((e: unknown) => setFailure(notAnswering("The Word file could not be chosen", e)));
  };
  const create = (copy: boolean) => (e?: FormEvent) => {
    e?.preventDefault();
    setFailure(null);
    commands
      .createWorkingDocument(project, name, copy)
      .then(said)
      .catch((err: unknown) => setFailure(notAnswering("The Working Document could not be made", err)));
  };
  return (
    <section className="no-document" aria-label="Choose or create a Working Document">
      <h2>{problem ? "The Working Document can't be opened" : "Choose or create a Working Document"}</h2>
      {problem ? <FailureNotice failure={problem} /> : <p className="muted">The Word file you are writing, kept in the Working Folder and saved into itself.</p>}
      <div className="form-buttons">
        <button type="button" className="primary" onClick={choose}>
          {problem ? "Choose another…" : "Choose a Word file…"}
        </button>
      </div>
      <form className="create-document" onSubmit={create(false)} aria-label="Create a new one">
        <label>
          Or create a new one, named
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="Response" />
        </label>
        <div className="form-buttons">
          <button type="submit" disabled={!name.trim()}>
            Create it blank
          </button>
          <button type="button" disabled={!name.trim()} onClick={() => create(true)()}>
            Create it as a copy of a Word file…
          </button>
        </div>
      </form>
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
