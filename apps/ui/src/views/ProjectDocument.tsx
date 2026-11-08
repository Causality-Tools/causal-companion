import { lazy, Suspense, useEffect, useState } from "react";
import { commands, type CitationView, type DocumentText, type Failure } from "../bindings";
import { DocumentView } from "./DocumentView";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

// The Word editor and its 5 MB of script load only when a Word document is opened in it (S090).
const WordEditor = lazy(() => import("./WordEditor"));

/** A cited span's document, loaded from the core by the citation's document id and opened at the span. */
export function ProjectDocument({ project, citation, onClose }: { project: string; citation: CitationView; onClose: () => void }) {
  const [doc, setDoc] = useState<DocumentText | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [editing, setEditing] = useState(false);

  useEffect(() => {
    let live = true;
    setDoc(null);
    setFailure(null);
    commands
      .documentText(project, citation.doc)
      .then((r) => {
        if (!live) return;
        if (r.status === "ok") setDoc(r.data);
        else setFailure(r.error);
      })
      .catch((e: unknown) => live && setFailure(notAnswering("The document could not be opened", e)));
    return () => {
      live = false;
    };
  }, [project, citation]);

  if (failure)
    return (
      <section className="document" aria-label="Document">
        <FailureNotice failure={failure} />
        <button type="button" onClick={onClose}>
          Close
        </button>
      </section>
    );
  const title = doc?.title ?? citation.title ?? "Document";
  if (editing)
    return (
      <Suspense fallback={<p className="empty">Opening the editor…</p>}>
        <WordEditor project={project} doc={citation.doc} title={title} onClose={() => setEditing(false)} />
      </Suspense>
    );
  return (
    <DocumentView
      title={title}
      text={doc?.text ?? null}
      start={citation.start}
      end={citation.end}
      place={citation.place ?? undefined}
      onClose={onClose}
      onEdit={title.toLowerCase().endsWith(".docx") ? () => setEditing(true) : undefined}
    />
  );
}
