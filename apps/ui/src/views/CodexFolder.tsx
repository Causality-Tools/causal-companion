import { useEffect, useState } from "react";
import { commands, type Failure, type WorkspaceFolderView_Serialize } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

type Asked = Promise<{ status: "ok"; data: WorkspaceFolderView_Serialize } | { status: "error"; error: Failure }>;

// Parked by ADR 0121 (S336): the Wiki is a folder of Markdown files in each project's Working Folder, said in
// the Wiki's own view (ProjectCodex), so the start screen asks nothing and Settings shows no folder. These
// components are kept as built, shown nowhere, not deleted.

/** The workspace folder as the core says it is, with the person's answers handed to it (S058). */
function useCodexFolder() {
  const [folder, setFolder] = useState<WorkspaceFolderView_Serialize | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const take = (what: string, asked: Asked) => {
    setFailure(null);
    asked
      .then((r) => (r.status === "error" ? setFailure(r.error) : setFolder(r.data)))
      .catch((e: unknown) => setFailure(notAnswering(what, e)));
  };
  useEffect(() => {
    take("The Wiki's folder could not be read", commands.codexFolder());
  }, []);
  return {
    folder,
    failure,
    choose: () => take("The folder could not be chosen", commands.setCodexFolder(true)),
    notNow: () => take("The answer could not be kept", commands.setCodexFolder(false)),
    dismiss: () => take("The notice could not be dismissed", commands.dismissCodexFolderNotice()),
  };
}

/** What the session's mirrors said: a failure naming the folder, with Dismiss, and the files edited by hand. */
function Notices({ folder, onDismiss }: { folder: WorkspaceFolderView_Serialize; onDismiss: () => void }) {
  return (
    <>
      {folder.notice ? (
        <div className="folder-notice" role="alert">
          <p>{folder.notice}</p>
          <button type="button" className="quiet" onClick={onDismiss}>
            Dismiss
          </button>
        </div>
      ) : null}
      {folder.edited.length > 0 ? (
        <div className="folder-notice" aria-label="Edited in the folder">
          <p>
            Edited by hand in the Wiki's folder, so left as you made them and never read back: the Wiki keeps its own
            pages. Delete a file to have it written again.
          </p>
          <ul className="small">
            {folder.edited.map((f) => (
              <li key={f}>{f}</li>
            ))}
          </ul>
        </div>
      ) : null}
    </>
  );
}

/**
 * The first launch's question on the start screen (S058): where the Wiki is mirrored as plain files, asked
 * while the core says it is not asked yet. "Choose a folder…" opens the system's folder dialog in the core,
 * which proves the folder writable before keeping it; "Not now" is kept, and Settings can choose one later.
 */
export function CodexFolderQuestion() {
  const { folder, failure, choose, notNow, dismiss } = useCodexFolder();
  if (!folder) return failure ? <FailureNotice failure={failure} /> : null;
  return (
    <>
      {failure ? <FailureNotice failure={failure} /> : null}
      {folder.state === "notAsked" ? (
        <section className="folder-notice" aria-label="The Wiki's folder">
          <h3>Keep the Wiki in a folder too?</h3>
          <p>
            The app can write the Wiki's pages as plain files into a folder you choose, so you can open them in other
            tools. It writes them one way: an edit there is noticed, never read back. Nothing is made until you choose.
          </p>
          <div className="form-buttons">
            <button type="button" className="primary" onClick={choose}>
              Choose a folder…
            </button>
            <button type="button" className="quiet" onClick={notNow}>
              Not now
            </button>
          </div>
        </section>
      ) : null}
      <Notices folder={folder} onDismiss={dismiss} />
    </>
  );
}

/** The workspace folder in Settings (S058): where the Wiki is mirrored, in the core's words, and a way to change it. */
export function CodexFolderSettings() {
  const { folder, failure, choose, dismiss } = useCodexFolder();
  return (
    <section className="settings-section" aria-label="Wiki folder">
      <h3>Wiki folder</h3>
      {failure ? <FailureNotice failure={failure} /> : null}
      {folder ? (
        <>
          <p className="muted small">{folder.words}</p>
          <div className="form-buttons">
            <button type="button" onClick={choose}>
              {folder.state === "chosen" ? "Change folder…" : "Choose a folder…"}
            </button>
          </div>
          <Notices folder={folder} onDismiss={dismiss} />
        </>
      ) : null}
    </section>
  );
}
