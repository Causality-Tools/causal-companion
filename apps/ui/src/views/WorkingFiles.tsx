import { useEffect, useState } from "react";
import { commands, type Failure, type FileView, type WorkingFilesView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * The Working Folder's files; choosing a mapped one opens it read only over the Companion pane (S164). Listed again
 * after a map, after an answered turn, which may have made or changed a file and kept a backup (S352), and
 * whenever the Working Document changes, so the file chosen or made is marked at once (S304).
 * The folder the project keeps its Wiki in is one closed row until the person opens it (S342).
 */
export function WorkingFiles({ project, refresh, working = null, onOpen }: { project: string; refresh: number; working?: string | null; onOpen: (f: FileView) => void }) {
  const [files, setFiles] = useState<WorkingFilesView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  // The Wiki's folder is listed closed; the person opens it here, and it stays as they left it (S342).
  const [wikiOpen, setWikiOpen] = useState(false);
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
  return (
    <section className="pane-section" aria-label="Working Folder">
      <h3 className="pane-heading">Working Folder{files ? ` · ${files.folder}` : ""}</h3>
      {failure ? <FailureNotice failure={failure} /> : null}
      <ul className="file-list">
        {(files?.files ?? []).filter((f) => wikiOpen || !f.inside).map((f) => (
          <li key={f.path} style={{ paddingLeft: `${f.depth * 12}px` }}>
            {f.wiki ? (
              <button
                type="button"
                className="file folder"
                aria-expanded={wikiOpen}
                onClick={() => setWikiOpen(!wikiOpen)}
                title={wikiOpen ? "Close the Wiki's folder" : "Show the Wiki's files"}
              >
                {wikiOpen ? "▾" : "▸"} {f.name}
                <span className="muted"> · the Wiki's pages</span>
              </button>
            ) : f.folder ? (
              <span className="file folder">{f.name}</span>
            ) : (
              <button
                type="button"
                className={f.working ? "file working" : "file"}
                onClick={() => onOpen(f)}
                title={f.doc ? "Open it read only" : "Not mapped yet"}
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
