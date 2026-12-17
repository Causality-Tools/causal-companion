import { useEffect, useState } from "react";
import { commands, type Failure, type FileView, type WorkingFilesView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { Fold, foldersOf, useFolds } from "./folds";

/**
 * The Working Folder's files; choosing a mapped one opens it read only over the Companion pane (S164). Listed again
 * after a map, after an answered turn, which may have made or changed a file and kept a backup (S352), and
 * whenever the Working Document changes, so the file chosen or made is marked at once (S304).
 * Every folder is a row the person opens and closes, the one the project keeps its Wiki in among them (S342,
 * S439); they start closed, but for those the Working Document is in. A file there opens its page (S438).
 */
export function WorkingFiles({ project, refresh, working = null, onOpen }: { project: string; refresh: number; working?: string | null; onOpen: (f: FileView) => void }) {
  const [files, setFiles] = useState<WorkingFilesView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const folds = useFolds(`files:${project}`);
  useEffect(() => {
    let live = true;
    commands
      .workingFiles(project)
      .then((r) => live && (r.status === "ok" ? setFiles(r.data) : setFailure(r.error)))
      .catch((e: unknown) => live && setFailure(notAnswering("The Working Folder's files could not be listed", e)));
    return () => {
      live = false;
    };
  }, [project, refresh, working]);
  const rows = files?.files ?? [];
  const writing = rows.find((f) => f.working)?.path ?? "";
  useEffect(() => folds.set(foldersOf(writing), true), [writing]);
  return (
    <section className="pane-section" aria-label="Working Folder">
      <h3 className="pane-heading">Working Folder{files ? ` · ${files.folder}` : ""}</h3>
      {failure ? <FailureNotice failure={failure} /> : null}
      <ul className="file-list">
        {rows.filter((f) => foldersOf(f.path).every((in_) => folds.isOpen(in_))).map((f) => (
          <li key={f.path} style={{ paddingLeft: `${f.depth * 12}px` }}>
            {f.unlisted ? (
              <span className="file folder unlisted" title="Its files are not listed here: it is too deep, or the Working Folder is too large">
                {f.name}
                <span className="muted"> · not listed here</span>
              </span>
            ) : f.folder ? (
              <Fold className="file folder" open={folds.isOpen(f.path)} onFold={(open) => folds.set([f.path], open)}>
                {f.name}
                {f.wiki ? <span className="muted"> · the Wiki's pages</span> : null}
              </Fold>
            ) : (
              <button
                type="button"
                className={f.working ? "file working" : "file"}
                onClick={() => onOpen(f)}
                title={f.page ? "Open the page in the Wiki" : f.doc ? "Open it read only" : "Not mapped yet"}
              >
                {f.name}
                {f.working ? <span className="muted"> · Working Document</span> : null}
              </button>
            )}
          </li>
        ))}
      </ul>
      {files && files.backups > 0 ? <p className="muted small">Backups ({files.backups})</p> : null}
    </section>
  );
}
