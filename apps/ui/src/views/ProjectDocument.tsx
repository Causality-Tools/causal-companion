import { useEffect, useState } from "react";
import { commands, type CitationView, type DocumentText, type Failure } from "../bindings";
import { DocumentView } from "./DocumentView";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** A cited span's document, loaded from the core by the citation's document id and opened at the span. */
export function ProjectDocument({ project, citation, onClose }: { project: string; citation: CitationView; onClose: () => void }) {
  const [doc, setDoc] = useState<DocumentText | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);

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
  return (
    <DocumentView
      title={doc?.title ?? citation.title ?? "Document"}
      text={doc?.text ?? null}
      start={citation.start}
      end={citation.end}
      place={citation.place ?? undefined}
      onClose={onClose}
    />
  );
}
