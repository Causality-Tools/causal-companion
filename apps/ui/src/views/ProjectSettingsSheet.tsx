import { useEffect, useState, type FormEvent } from "react";
import { commands, type Failure, type ProjectSummary, type WorkingDocumentView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { HarnessSettings } from "./HarnessSettings";
import { notAnswering } from "./failures";
import { NoDocument } from "./NoDocument";
import { ProjectModules } from "./ProjectModules";
import { DocumentTypes } from "./DocumentTypes";
import { ProjectSettings } from "./ProjectSettings";

/**
 * A project's settings, in a sheet from the project switcher (S167): its name; its sources, its level and its saved
 * replies; its Working Document changed or cleared; its modules; the harness's settings as it tightens them for
 * itself (S105); Export…, which writes the project's file under a passphrase typed twice into a folder the system's
 * dialog chooses (S108); and Delete project…, which the core asks about in the system's dialog, naming the projects
 * that draw on it.
 */
export function ProjectSettingsSheet({
  project,
  projects,
  mapping,
  onSaved,
  onDocument,
  onDeleted,
}: {
  project: ProjectSummary;
  projects: ProjectSummary[];
  mapping: boolean;
  onSaved: (p: ProjectSummary) => void;
  onDocument: (d: WorkingDocumentView | null) => void;
  onDeleted: () => void;
}) {
  const [name, setName] = useState(project.name);
  const [doc, setDoc] = useState<WorkingDocumentView | null | undefined>(undefined);
  const [changing, setChanging] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [passphrase, setPassphrase] = useState("");
  const [again, setAgain] = useState("");
  const [exported, setExported] = useState<string | null>(null);

  useEffect(() => {
    commands
      .workingDocument(project.id)
      .then((r) => setDoc(r.status === "ok" ? r.data : null))
      .catch(() => setDoc(null));
  }, [project.id]);

  const rename = (e: FormEvent) => {
    e.preventDefault();
    setFailure(null);
    commands
      .renameProject(project.id, name)
      .then((r) => (r.status === "ok" ? onSaved(r.data) : setFailure(r.error)))
      .catch((err: unknown) => setFailure(notAnswering("The project could not be renamed; nothing changed", err)));
  };

  const clear = () => {
    setFailure(null);
    commands
      .clearWorkingDocument(project.id)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setDoc(null);
        onDocument(null);
      })
      .catch((err: unknown) => setFailure(notAnswering("The Working Document could not be cleared", err)));
  };

  const exportIt = (e: FormEvent) => {
    e.preventDefault();
    setFailure(null);
    setExported(null);
    commands
      .exportProject(project.id, passphrase, again)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        if (!r.data) return;
        setExported(r.data.words);
        setPassphrase("");
        setAgain("");
      })
      .catch((err: unknown) => setFailure(notAnswering("The project could not be exported; nothing was written", err)));
  };

  const remove = () => {
    setFailure(null);
    commands
      .deleteProject(project.id)
      .then((r) => (r.status !== "ok" ? setFailure(r.error) : r.data ? onDeleted() : undefined))
      .catch((err: unknown) => setFailure(notAnswering("The project could not be deleted; nothing changed", err)));
  };

  return (
    <div className="project-settings-sheet">
      <form className="settings-section" aria-label="Name" onSubmit={rename}>
        <h3>Name</h3>
        <div className="form-buttons">
          <input aria-label="The project's name" value={name} onChange={(e) => setName(e.target.value)} />
          <button type="submit" disabled={!name.trim() || name.trim() === project.name}>
            Rename
          </button>
        </div>
      </form>
      <section className="settings-section" aria-label="Working Document">
        <h3>Working Document</h3>
        {doc === undefined ? null : doc && !changing ? (
          <div className="form-buttons">
            <span>{doc.name}</span>
            <button type="button" onClick={() => setChanging(true)}>
              Change it…
            </button>
            <button type="button" onClick={clear}>
              Clear it
            </button>
          </div>
        ) : (
          <NoDocument
            project={project.id}
            onChosen={(d) => {
              if (!d) return;
              setDoc(d);
              setChanging(false);
              onDocument(d);
            }}
          />
        )}
      </section>
      <ProjectSettings project={project} projects={projects} onSaved={onSaved} />
      <ProjectModules project={project.id} mapping={mapping} />
      <DocumentTypes project={project.id} />
      <HarnessSettings project={project.id} />
      <form className="settings-section" aria-label="Export" onSubmit={exportIt}>
        <h3>Export</h3>
        <p className="muted small">
          A copy of the project to take with you, encrypted under a passphrase you choose. Only the passphrase opens
          it, and it is kept nowhere. Its folders and files are not touched.
        </p>
        <input
          type="password"
          aria-label="Passphrase"
          placeholder="Passphrase"
          autoComplete="new-password"
          value={passphrase}
          onChange={(e) => setPassphrase(e.target.value)}
        />
        <div className="form-buttons">
          <input
            type="password"
            aria-label="The passphrase again"
            placeholder="The passphrase again"
            autoComplete="new-password"
            value={again}
            onChange={(e) => setAgain(e.target.value)}
          />
          <button type="submit" disabled={!passphrase || !again}>
            Export…
          </button>
        </div>
        {exported ? <p className="small">{exported}</p> : null}
      </form>
      <section className="settings-section danger" aria-label="Delete">
        <h3>Delete project</h3>
        <p className="muted small">Its folders and files are not touched. You are asked first.</p>
        <button type="button" onClick={remove}>
          Delete project…
        </button>
      </section>
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}
