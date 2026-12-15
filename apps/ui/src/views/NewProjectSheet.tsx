import { useEffect, useState } from "react";
import {
  commands,
  events,
  type DraftCheckView,
  type DraftDocumentView,
  type Failure,
  type NewProjectDraft,
  type ProjectSummary,
  type ReadinessView,
} from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** A project the new one may draw on, in a few words: its level, its documents and when it was mapped. */
export function projectWords(p: ProjectSummary): string {
  const level = p.private ? "Private" : "Shared";
  if (!p.mapped) return `${level} · not mapped yet`;
  const docs = p.documents === 1 ? "1 document" : `${p.documents} documents`;
  return p.mappedOn ? `${level} · ${docs} · mapped ${p.mappedOn}` : `${level} · ${docs}`;
}

const EMPTY: NewProjectDraft = {
  name: "",
  folders: [],
  working: 0,
  drawOn: [],
  document: { kind: "skip" },
  private: false,
};

/** What the draft's Working Document is, in the person's words. */
function documentWords(d: DraftDocumentView, names: Record<string, string>): string | null {
  if (d.kind === "choose" && d.path) return `${names[d.path] ?? d.path}${d.backup ? ", after a backup copy is made" : ", which you have backed up"}`;
  if (d.kind === "create") return `A new document, ${d.name}${d.from ? `, a copy of ${names[d.from] ?? d.from}` : ", blank"}`;
  return null;
}

/**
 * New project, one sheet (S425, which made one of S165's three steps): the folder first, which names the project;
 * who may read it; and a Word document to work on, folded away since a project does without one until the person
 * wants it. The window holds the draft as the person fills it; the core checks each part, and the project can be made
 * once they are complete, the sheet saying what is missing. Made in one go, or nothing is, saying where it failed.
 * `ready` is what the app has to work with (S422): what is missing for this project is said before it is made.
 */
export function NewProjectSheet({
  projects,
  ready = null,
  onCreated,
  onCancel,
}: {
  projects: ProjectSummary[];
  ready?: ReadinessView | null;
  onCreated: (p: ProjectSummary) => void;
  onCancel: () => void;
}) {
  const [draft, setDraft] = useState<NewProjectDraft>(EMPTY);
  // The names the core gave each path it handed over, for showing them.
  const [names, setNames] = useState<Record<string, string>>({});
  // The Word document's part is folded until it is opened, or the core says the fault is there.
  const [documentOpen, setDocumentOpen] = useState(false);
  const [check, setCheck] = useState<DraftCheckView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [refused, setRefused] = useState<Failure[]>([]);
  const [newName, setNewName] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    commands
      .checkNewProject(draft)
      .then((r) => live && (r.status === "ok" ? setCheck(r.data) : setFailure(r.error)))
      .catch((e: unknown) => live && setFailure(notAnswering("The new project could not be checked", e)));
    return () => {
      live = false;
    };
  }, [draft]);

  const addFolders = (picked: { path: string; name: string }[]) => {
    setNames((n) => ({ ...n, ...Object.fromEntries(picked.map((p) => [p.path, p.name])) }));
    setDraft((d) => ({
      ...d,
      // The first folder names the project, until the person does.
      name: d.name === "" && d.folders.length === 0 ? (picked[0]?.name ?? "") : d.name,
      folders: [...d.folders, ...picked.filter((p) => !d.folders.some((f) => f.path === p.path)).map((p) => ({ path: p.path, keep: false }))],
    }));
  };

  // Folders dragged in from the Finder while the sheet is open come here.
  useEffect(() => {
    let gone = false;
    const stop = events.foldersDropped.listen((e) => {
      if (gone) return;
      commands
        .droppedFolders(e.payload.id)
        .then((r) => {
          if (r.status !== "ok") return setFailure(r.error);
          addFolders(r.data.folders);
          setRefused(r.data.refused);
        })
        .catch((err: unknown) => setFailure(notAnswering("The folders could not be added", err)));
    });
    return () => {
      gone = true;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, []);

  const addFolder = () => {
    setFailure(null);
    commands
      .pickFolder()
      .then((r) => (r.status !== "ok" ? setFailure(r.error) : r.data ? addFolders([r.data]) : undefined))
      .catch((e: unknown) => setFailure(notAnswering("The folder dialog could not be opened", e)));
  };

  const removeFolder = (i: number) =>
    setDraft((d) => ({
      ...d,
      folders: d.folders.filter((_, j) => j !== i),
      working: d.working === i ? 0 : d.working > i ? d.working - 1 : d.working,
    }));

  const useProject = (i: number, project: string) =>
    setDraft((d) => ({
      ...d,
      folders: d.folders.filter((_, j) => j !== i),
      working: d.working === i ? 0 : d.working > i ? d.working - 1 : d.working,
      drawOn: d.drawOn.includes(project) ? d.drawOn : [...d.drawOn, project],
    }));

  const workingFolder = draft.folders[draft.working]?.path;

  const chooseDocument = async () => {
    setFailure(null);
    if (!workingFolder) return;
    const r = await commands.pickWordFile(workingFolder, "Choose the Word file you are writing");
    if (r.status !== "ok") return setFailure(r.error);
    if (!r.data) return;
    const file = r.data;
    const warned = await commands.askBackup(file.name);
    if (warned.status !== "ok") return setFailure(warned.error);
    if (warned.data === "cancel") return;
    setNames((n) => ({ ...n, [file.path]: file.name }));
    setDraft((d) => ({ ...d, document: { kind: "choose", path: file.path, backup: warned.data === "make" } }));
  };

  const createDocument = async (copy: boolean) => {
    setFailure(null);
    let from: string | undefined;
    if (copy) {
      if (!workingFolder) return;
      const r = await commands.pickWordFile(workingFolder, "Choose the Word file to copy");
      if (r.status !== "ok") return setFailure(r.error);
      if (!r.data) return;
      const file = r.data;
      setNames((n) => ({ ...n, [file.path]: file.name }));
      from = file.path;
    }
    setDraft((d) => ({ ...d, document: { kind: "create", name: newName, from } }));
  };

  const make = () => {
    setBusy(true);
    setFailure(null);
    commands
      .makeNewProject(draft)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        if (r.data.project) return onCreated(r.data.project);
        if (r.data.step === 1) setDocumentOpen(true);
        setFailure(r.data.failure ?? null);
      })
      .catch((e: unknown) => setFailure(notAnswering("The project could not be made; nothing was made", e)))
      .finally(() => setBusy(false));
  };

  const missing = check?.steps.find((s) => !s.complete)?.missing;
  const others = projects.filter((p) => !draft.drawOn.includes(p.id));
  // What the app lacks for a project at this level, in the core's words.
  const lacks = ready === null ? null : !ready.ready ? ready.lines.find((l) => !l.ready && !l.optional)?.words : draft.private ? ready.private : null;
  return (
    <div className="new-project-sheet" aria-label="New project">
      <section className="sheet-step" aria-label="Folders">
        <h3 className="pane-heading">Folder</h3>
        <ul className="source-list">
          {draft.folders.map((f, i) => {
            const c = check?.folders[i];
            return (
              <li key={f.path} className={c?.problem ? "source gone" : "source"}>
                <span className="source-name" title={f.path}>
                  {names[f.path] ?? c?.name ?? f.path}
                </span>{" "}
                {i === draft.working ? (
                  <span className="badge-working">Working Folder</span>
                ) : (
                  <button type="button" onClick={() => setDraft({ ...draft, working: i })} aria-label={`Make ${names[f.path] ?? f.path} the Working Folder`}>
                    Make it the Working Folder
                  </button>
                )}{" "}
                <button type="button" onClick={() => removeFolder(i)} aria-label={`Remove ${names[f.path] ?? f.path}`}>
                  Remove
                </button>
                {c?.problem ? <p className="failure small">{c.problem}</p> : null}
                {c?.project ? (
                  <div className="offer">
                    <p className="small">
                      {names[f.path] ?? c.name} is already the project {c.projectName}'s folder. Draw on that project, so nothing is mapped
                      twice, or keep the folder.
                    </p>
                    <button type="button" onClick={() => useProject(i, c.project ?? "")}>
                      Use the project
                    </button>{" "}
                    <button
                      type="button"
                      onClick={() => setDraft({ ...draft, folders: draft.folders.map((x, j) => (j === i ? { ...x, keep: true } : x)) })}
                    >
                      Keep the folder
                    </button>
                  </div>
                ) : null}
              </li>
            );
          })}
          {draft.drawOn.map((id) => {
            const p = projects.find((x) => x.id === id);
            return (
              <li key={id} className={check?.gone.includes(id) ? "source gone" : "source"}>
                <span className="source-name">{p?.name ?? "A deleted project"}</span>{" "}
                <span className="muted">{p ? `Project · ${projectWords(p)}` : "deleted since the sheet opened"}</span>{" "}
                <button type="button" onClick={() => setDraft({ ...draft, drawOn: draft.drawOn.filter((x) => x !== id) })} aria-label={`Remove ${p?.name ?? id}`}>
                  Remove
                </button>
              </li>
            );
          })}
        </ul>
        <div className="form-buttons">
          <button type="button" onClick={addFolder}>
            Add a folder…
          </button>
          {others.length > 0 ? (
            <label className="inline">
              Add a project…
              <select value="" onChange={(e) => e.target.value && setDraft({ ...draft, drawOn: [...draft.drawOn, e.target.value] })}>
                <option value="">Choose one</option>
                {others.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} ({projectWords(p)})
                  </option>
                ))}
              </select>
            </label>
          ) : null}
        </div>
        <p className="muted small">Or drag folders in from the Finder. The app reads what they hold, and writes its Wiki in a folder called wiki in the first.</p>
        {refused.map((r) => (
          <FailureNotice key={r.message} failure={r} />
        ))}
        <label>
          Name
          <input value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
        </label>
      </section>
      <section className="sheet-step" aria-label="Who may read it">
        <fieldset className="sharing-choice">
          <legend>Who may read it</legend>
          <label className="check">
            <input type="radio" name="sharing" aria-label="Shared" checked={!draft.private} onChange={() => setDraft({ ...draft, private: false })} />
            <span>
              <strong>Shared</strong> <span className="muted">Hosts on your own network, and any you trust. What it learns helps your other projects.</span>
            </span>
          </label>
          <label className="check">
            <input type="radio" name="sharing" aria-label="Private" checked={draft.private} onChange={() => setDraft({ ...draft, private: true })} />
            <span>
              <strong>Private</strong> <span className="muted">Only this computer and the hosts you trust. Nothing it learns leaves it.</span>
            </span>
          </label>
        </fieldset>
        {check && draft.name.trim() ? (
          <details className="sharing-more">
            <summary>What that means</summary>
            <p className="small">{check.sharingWords}</p>
          </details>
        ) : null}
        {check?.privateWarnings.map((w) => (
          <p key={w} className="sharing-change" role="note">
            {w}
          </p>
        ))}
        {lacks ? (
          <p className="sharing-change" role="note">
            {lacks}
          </p>
        ) : null}
      </section>
      <details className="sheet-document" open={documentOpen} onToggle={(e) => setDocumentOpen(e.currentTarget.open)}>
        <summary>
          A Word document to write in <span className="muted">{documentWords(draft.document, names) ?? "none yet; you can choose one at any time"}</span>
        </summary>
        <section className="sheet-step" aria-label="Working Document">
        <p>
          The Word file you are writing, in the Working Folder,{" "}
          <strong>{workingFolder ? (names[workingFolder] ?? workingFolder) : ""}</strong>. The app saves your edits into it.
        </p>
        {documentWords(draft.document, names) ? <p className="chosen">Chosen: {documentWords(draft.document, names)}</p> : null}
        {workingFolder ? null : <p className="muted">Add the folder first: the document lives in it.</p>}
        <div className="form-buttons">
          <button type="button" disabled={!workingFolder} onClick={() => void chooseDocument()}>
            Choose a Word file…
          </button>
        </div>
        <label>
          Or create a new one, named
          <input value={newName} onChange={(e) => setNewName(e.target.value)} />
        </label>
        <div className="form-buttons">
          <button type="button" disabled={!workingFolder || !newName.trim()} onClick={() => void createDocument(false)}>
            Create it blank
          </button>
          <button type="button" disabled={!workingFolder || !newName.trim()} onClick={() => void createDocument(true)}>
            Create it as a copy of a Word file…
          </button>
          {draft.document.kind === "skip" ? null : (
            <button type="button" onClick={() => setDraft({ ...draft, document: { kind: "skip" } })}>
              No document for now
            </button>
          )}
        </div>
        </section>
      </details>
      {missing ? (
        <p className="missing" role="status">
          {missing}
        </p>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
      <div className="form-buttons sheet-foot">
        <button type="button" onClick={onCancel}>
          Cancel
        </button>
        <button type="button" className="primary" disabled={busy || !check?.steps.every((s) => s.complete)} onClick={make}>
          {busy ? "Making it…" : "Make the project"}
        </button>
      </div>
    </div>
  );
}
