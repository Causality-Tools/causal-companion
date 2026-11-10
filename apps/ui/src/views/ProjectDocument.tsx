import { lazy, Suspense, useEffect, useState } from "react";
import { commands, type CitationView, type DeckSlides, type DocumentText, type Failure } from "../bindings";
import { DeckView } from "./DeckView";
import { DocumentView } from "./DocumentView";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

// The Word editor and its 5 MB of script load only when a Word document is opened in it (S090).
const WordEditor = lazy(() => import("./WordEditor"));

const isDeck = (title: string) => title.toLowerCase().endsWith(".pptx");

/**
 * A cited span's document, loaded from the core by the citation's document id and opened at the span. A deck
 * shows its slides (S090): each one's text, pictures, notes and sources, at the slide that holds the span; if
 * its slides cannot be read, its text is shown as any document's, saying why.
 */
export function ProjectDocument({
  project,
  citation,
  onClose,
  onOpenCitation,
}: {
  project: string;
  citation: CitationView;
  onClose: () => void;
  /** A source of a claim on a deck's slide, opened in this pane in its turn. */
  onOpenCitation?: (c: CitationView) => void;
}) {
  const [doc, setDoc] = useState<DocumentText | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [editing, setEditing] = useState(false);
  const [deck, setDeck] = useState<DeckSlides | null>(null);
  const [noDeck, setNoDeck] = useState<Failure | null>(null);
  const deckTitle = doc && isDeck(doc.title) ? doc.title : null;

  useEffect(() => {
    let live = true;
    setDeck(null);
    setNoDeck(null);
    if (!deckTitle) return;
    commands
      .deckSlides(project, citation.doc, citation.start === citation.end ? null : citation.start)
      .then((r) => {
        if (!live) return;
        if (r.status === "ok") setDeck(r.data);
        else setNoDeck(r.error);
      })
      .catch((e: unknown) => live && setNoDeck(notAnswering("The deck's slides could not be read", e)));
    return () => {
      live = false;
    };
  }, [project, citation, deckTitle]);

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
  if (doc && deckTitle && !noDeck) {
    // The cited passage's words, from the deck's parsed text, counted in characters as the core counts them.
    const chars = Array.from(doc.text);
    const fits = citation.start < citation.end && citation.end <= chars.length;
    return (
      <DeckView
        title={title}
        deck={deck}
        passage={fits ? chars.slice(citation.start, citation.end).join("") : null}
        place={citation.place ?? undefined}
        onClose={onClose}
        onOpenCitation={onOpenCitation}
      />
    );
  }
  return (
    <>
      {noDeck ? <FailureNotice failure={noDeck} /> : null}
      <DocumentView
        title={title}
        text={doc?.text ?? null}
        start={citation.start}
        end={citation.end}
        place={citation.place ?? undefined}
        onClose={onClose}
        onEdit={title.toLowerCase().endsWith(".docx") ? () => setEditing(true) : undefined}
      />
    </>
  );
}
