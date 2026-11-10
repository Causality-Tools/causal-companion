import { useEffect, useMemo, useRef, useState } from "react";
import { DocxEditor, useFonts, type DocxEditorRef } from "@docx-editor.dev/react";
import { packagedFonts } from "@docx-editor.dev/fonts";
import "@docx-editor.dev/core/styles/editor.css";
import "@docx-editor.dev/react/styles.css";
import { commands, type ClaimStateView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { claimWords } from "./claimWords";
import { OWN_AUTHOR, OWN_TRACKED, THEIR_TEXT_EVENT, TheirText } from "./TheirText";
import { REVIEW_MODULES, ReviewMargin, Reviewing, Unresolved, useReviewing, type ReviewEngine } from "./Review";

export { claimWords } from "./claimWords";
/**
 * The editor's fonts come from the app's own bundled files through the core; nothing is fetched (S084). The
 * editor asks by the font file's address; only its name is passed on.
 */
async function bundledFont(input: RequestInfo | URL): Promise<Response> {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  const file = decodeURIComponent(url.split("/").pop() ?? "");
  const r = await commands.editorFont(file);
  return r.status === "ok" ? new Response(new Uint8Array(r.data)) : new Response(null, { status: 404 });
}

export type WordEditorProps = { project: string; doc: string; title: string; onClose: () => void };

/**
 * A Word document in eigenpal's open-core editor, beside the claims the app anchored in it (S090, ADR 0079).
 * Saving hands the bytes to the core, which writes a new version beside the original and reads its claims
 * again. Tracked changes by anyone but the person, another party's or the app's own, are reviewed in the margin,
 * a card each with Accept and Reject (S178); while one that can be decided here is pending the person's edits
 * are tracked as theirs. An edit that would still change their tracked text is refused by the editor and this
 * view says why, with Word one click away; the core's refusal of a save that wrote into it stays behind that.
 */
export default function WordEditor({ project, doc, title, onClose }: WordEditorProps) {
  const ref = useRef<DocxEditorRef>(null);
  const fonts = useFonts(useMemo(() => packagedFonts({ fetcher: bundledFont as typeof fetch }), []));
  const [bytes, setBytes] = useState<Uint8Array | null>(null);
  const [claims, setClaims] = useState<ClaimStateView[]>([]);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  // An edit the editor refused because it fell in another party's tracked text, said until the next edit.
  const [theirs, setTheirs] = useState(false);
  const stopTheirs = useRef<(() => void) | null>(null);
  useEffect(() => () => stopTheirs.current?.(), []);
  // Their tracked changes still to decide, and the last decision the editor refused (S178).
  const review = useReviewing();
  const [engine, setEngine] = useState<ReviewEngine | null>(null);

  useEffect(() => {
    let live = true;
    commands
      .wordDocument(project, doc)
      .then((r) => {
        if (!live) return;
        if (r.status === "ok") {
          setBytes(new Uint8Array(r.data.bytes));
          setClaims(r.data.claims);
        } else setFailure(r.error);
      })
      .catch((e: unknown) => live && setFailure(notAnswering("The document could not be opened", e)));
    return () => {
      live = false;
    };
  }, [project, doc]);

  async function save() {
    setFailure(null);
    setSaved(null);
    const buf = await ref.current?.save();
    if (!buf) return;
    const r = await commands.saveWordVersion(project, doc, Array.from(new Uint8Array(buf)));
    if (r.status === "ok") {
      setClaims(r.data.claims);
      setSaved(r.data.file);
    } else setFailure(r.error);
  }

  async function openInWord() {
    const r = await commands.openInWord(project, doc);
    if (r.status === "error") setFailure(r.error);
  }


  return (
    <section className="word-editor" aria-label={`Editing: ${title}`}>
      <header className="document-head">
        <h2 className="document-title">{title}</h2>
        <div className="word-actions">
          <button type="button" onClick={() => void save()} disabled={bytes === null}>
            Save as a new version
          </button>
          <button type="button" onClick={() => void openInWord()}>
            Open in Word
          </button>
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
      </header>
      {failure ? <FailureNotice failure={failure} /> : null}
      {saved ? <p className="saved">{`Saved as ${saved}`}</p> : null}
      <Reviewing pending={review.pending} />
      {theirs ? <TheirText onOpenInWord={() => void openInWord()} /> : null}
      {review.unresolved ? <Unresolved words={review.unresolved} onOpenInWord={() => void openInWord()} /> : null}
      <div className="word-body">
        <div className="word-page">
          {bytes === null ? (
            <p className="empty">Opening the document…</p>
          ) : (
            <DocxEditor
              ref={ref}
              document={bytes}
              mode={review.mode}
              modules={REVIEW_MODULES}
              fonts={fonts}
              author={OWN_AUTHOR}
              contentLockPolicy={OWN_TRACKED}
              onReady={(ed) => {
                setEngine(ed as unknown as ReviewEngine);
                stopTheirs.current?.();
                stopTheirs.current =
                  (ed as unknown as { on?: (event: string, handler: () => void) => () => void }).on?.(THEIR_TEXT_EVENT, () =>
                    setTheirs(true),
                  ) ?? null;
              }}
              onChange={(c) => {
                if (!c.source) setTheirs(false);
                if (!c.source) review.setUnresolved(null);
              }}
            />
          )}
        </div>
        <ReviewMargin
          engine={bytes === null ? null : engine}
          onPending={review.setPending}
          onUnresolved={review.setUnresolved}
          onOpenInWord={() => void openInWord()}
        />
        <aside className="word-claims" aria-label="Claims">
          <h3>Claims</h3>
          {claims.length === 0 ? (
            <p className="empty">No claim of the app's is anchored in this document.</p>
          ) : (
            <ol>
              {claims.map((c) => (
                <li key={c.id} className={`claim-${c.state}`}>
                  <span className="claim-text">{c.text ?? c.id}</span>
                  <span className="claim-state">{claimWords(c.state)}</span>
                </li>
              ))}
            </ol>
          )}
        </aside>
      </div>
    </section>
  );
}
