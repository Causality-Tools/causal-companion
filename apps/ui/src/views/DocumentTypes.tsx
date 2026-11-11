import { useEffect, useState } from "react";
import { commands, type DocumentTypeView_Serialize, type DocumentTypesView_Serialize, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** What a type is written in, in words. */
function writtenIn(t: DocumentTypeView_Serialize): string {
  if (!t.template) return "Written in the default template.";
  return `Written in ${t.template}.`;
}

/**
 * A project's document types (S120): those it holds, each a copy of the person's library entry, with "1
 * update available" and "Review the changes" when the library's entry has changed since; then the rest of
 * the library, the person's own and those from packs, each taken into the project with its template. Each
 * document's type, the person's choice or System One's suggestion, is counted. View state only: what is
 * held and chosen is the core's.
 */
export function DocumentTypes({ project }: { project: string }) {
  const [view, setView] = useState<DocumentTypesView_Serialize | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    commands
      .documentTypes(project)
      .then((r) => {
        if (!live) return;
        if (r.status === "ok") setView(r.data);
        else setFailure(r.error);
      })
      .catch((e: unknown) => {
        if (live) setFailure(notAnswering("The document types could not be listed", e));
      });
    return () => {
      live = false;
    };
  }, [project]);

  const take = (t: DocumentTypeView_Serialize) => {
    setBusy(true);
    commands
      .takeDocumentType(project, t.id)
      .then((r) => {
        if (r.status === "ok") {
          setView(r.data);
          setFailure(null);
        } else setFailure(r.error);
      })
      .catch((e: unknown) => setFailure(notAnswering("The document type could not be taken in", e)))
      .finally(() => setBusy(false));
  };

  if (view === null) return failure ? <FailureNotice failure={failure} /> : null;
  if (view.held.length === 0 && view.library.length === 0) return null;
  const suggested = view.documents.filter((d) => d.chosen === null && d.suggested !== null).length;
  const chosen = view.documents.filter((d) => d.chosen !== null).length;
  return (
    <details className="document-types">
      <summary>Document types: {view.held.length === 0 ? "none held" : `${view.held.length} held`}</summary>
      {view.held.length > 0 ? (
        <ul className="document-type-list" aria-label="Held in this project">
          {view.held.map((t) => (
            <li key={t.id}>
              <strong>{t.name}</strong> <span className="muted">{writtenIn(t)}</span>
              {t.update ? (
                <>
                  {" "}
                  <span className="pack-role">1 update available</span>{" "}
                  <button type="button" disabled={busy} onClick={() => take(t)}>
                    Review the changes
                  </button>
                </>
              ) : null}
              <p className="muted">{t.recognise}</p>
            </li>
          ))}
        </ul>
      ) : null}
      {view.library.length > 0 ? (
        <ul className="document-type-list" aria-label="In your library">
          {view.library.map((t) => (
            <li key={t.id}>
              {t.name} <span className="muted">{t.module ? "From packs." : "Your own."}</span>{" "}
              <button type="button" disabled={busy} onClick={() => take(t)}>
                Take into this project
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      {view.documents.length > 0 ? (
        <p className="muted small">
          {`${chosen} ${chosen === 1 ? "document has" : "documents have"} a type you chose; ${suggested} ${suggested === 1 ? "has" : "have"} a suggested type only.`}
        </p>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </details>
  );
}
