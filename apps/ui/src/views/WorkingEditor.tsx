import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  DocxEditor,
  useFonts,
  type DocxEditorRef,
} from "@docx-editor.dev/react";
import { packagedFonts } from "@docx-editor.dev/fonts";
import "@docx-editor.dev/core/styles/editor.css";
import "@docx-editor.dev/react/styles.css";
import {
  commands,
  events,
  type ClaimStateView,
  type Failure,
  type KeepView,
} from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { claimWords } from "./claimWords";

/** How often the window asks the core whether the file changed outside the app. */
export const STAMP_EVERY_MS = 5000;

/** The editor's fonts, from the app's own bundled files through the core; nothing is fetched (S084). */
async function bundledFont(input: RequestInfo | URL): Promise<Response> {
  const url =
    typeof input === "string"
      ? input
      : input instanceof URL
        ? input.href
        : input.url;
  const file = decodeURIComponent(url.split("/").pop() ?? "");
  const r = await commands.editorFont(file);
  return r.status === "ok"
    ? new Response(new Uint8Array(r.data))
    : new Response(null, { status: 404 });
}

export type WorkingEditorHandle = {
  /** Saves; whether it saved. */
  save: () => Promise<boolean>;
};

export type WorkingEditorState = { name: string; unsaved: boolean };

type Opened = {
  name: string;
  bytes: Uint8Array;
  stamp: string;
  claims: ClaimStateView[];
};

/**
 * The Working Document in eigenpal's editor, saved into itself like Word (S163, ADR 0085). Save and ⌘S hand
 * the bytes to the core with the stamp of the file as it was opened; the core writes it through a temporary
 * file and reads its claims again. A change made to the file outside the app is noticed: with nothing unsaved
 * it is read again and said; with unsaved edits the person chooses whose to keep, the other kept as a copy.
 * Closing the window or quitting with unsaved edits is asked about by the core, which tells this view to save.
 */
const WorkingEditor = forwardRef<
  WorkingEditorHandle,
  { project: string; onState?: (s: WorkingEditorState) => void }
>(function WorkingEditor({ project, onState }, handle) {
  const ref = useRef<DocxEditorRef>(null);
  const fonts = useFonts(
    useMemo(() => packagedFonts({ fetcher: bundledFont as typeof fetch }), []),
  );
  const [doc, setDoc] = useState<Opened | null>(null);
  const [unsaved, setUnsaved] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [changedOutside, setChangedOutside] = useState(false);
  // Bumped each time the file is read from disk, so the editor loads it afresh; a save keeps the editor.
  const [loads, setLoads] = useState(0);
  // The latest values, for the timer and the events, which outlive a render.
  const live = useRef({ doc, unsaved });
  live.current = { doc, unsaved };

  const open = useCallback(
    (said?: string) =>
      commands
        .openWorkingDocument(project)
        .then((r) => {
          if (r.status !== "ok") return setFailure(r.error);
          setDoc({
            name: r.data.name,
            bytes: new Uint8Array(r.data.bytes),
            stamp: r.data.stamp,
            claims: r.data.claims,
          });
          setLoads((n) => n + 1);
          setUnsaved(false);
          setChangedOutside(false);
          setNote(said ?? null);
        })
        .catch((e: unknown) =>
          setFailure(
            notAnswering("The Working Document could not be opened", e),
          ),
        ),
    [project],
  );

  useEffect(() => {
    setDoc(null);
    setFailure(null);
    void open();
  }, [open]);

  useEffect(() => {
    if (doc) onState?.({ name: doc.name, unsaved });
    void commands
      .setUnsaved(doc && unsaved ? doc.name : null)
      .catch(() => undefined);
  }, [doc, unsaved, onState]);
  useEffect(
    () => () => void commands.setUnsaved(null).catch(() => undefined),
    [],
  );

  const save = useCallback(
    async (keep: KeepView | null = null): Promise<boolean> => {
      const current = live.current.doc;
      if (!current) return false;
      setFailure(null);
      setNote(null);
      const buf = await ref.current?.save();
      if (!buf) return false;
      const r = await commands.saveWorkingDocument(
        project,
        Array.from(new Uint8Array(buf)),
        current.stamp,
        keep,
      );
      if (r.status !== "ok") {
        if (r.error.problem === "app/changed-outside") setChangedOutside(true);
        else setFailure(r.error);
        return false;
      }
      if (keep === "theirs") {
        await open(
          `Kept the file as it was changed; your edits are in ${r.data.kept ?? "a copy beside it"}.`,
        );
        return true;
      }
      setDoc({ ...current, stamp: r.data.stamp, claims: r.data.claims });
      setUnsaved(false);
      setChangedOutside(false);
      setNote(
        r.data.kept
          ? `Saved. The file as it was changed is kept as ${r.data.kept}.`
          : null,
      );
      return true;
    },
    [project, open],
  );

  useImperativeHandle(handle, () => ({ save: () => save() }), [save]);

  // ⌘S saves, as in Word.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        void save();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [save]);

  // A change made outside the app, noticed while the document is open.
  useEffect(() => {
    const timer = window.setInterval(() => {
      const { doc: current, unsaved: dirty } = live.current;
      if (!current) return;
      commands
        .workingDocumentStamp(project)
        .then((r) => {
          if (r.status !== "ok" || r.data === current.stamp) return;
          if (dirty) setChangedOutside(true);
          else
            void open(
              `${current.name} was changed outside the app, and read again.`,
            );
        })
        .catch(() => undefined);
    }, STAMP_EVERY_MS);
    return () => window.clearInterval(timer);
  }, [project, open]);

  // The person chose Save when the window was closing or the app quitting.
  useEffect(() => {
    let gone = false;
    const stop = events.saveThenClose.listen((e) => {
      if (gone) return;
      void save().then((ok) => {
        if (ok) void commands.closeAfterSave(e.payload.quit);
      });
    });
    return () => {
      gone = true;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [save]);

  const openInWord = async () => {
    const r = await commands.openWorkingInWord(project);
    if (r.status === "error") setFailure(r.error);
  };

  return (
    <section
      className="working-editor"
      aria-label={doc ? `Working Document: ${doc.name}` : "Working Document"}
    >
      <header className="document-head">
        <h2 className="document-title">{doc?.name ?? "Opening…"}</h2>
        <span
          className={unsaved ? "save-state unsaved" : "save-state"}
          role="status"
        >
          {doc ? (unsaved ? "Unsaved changes" : "Saved") : ""}
        </span>
        <div className="word-actions">
          <button
            type="button"
            onClick={() => void save()}
            disabled={!doc}
            aria-keyshortcuts="Meta+S"
          >
            Save
          </button>
          <button
            type="button"
            onClick={() => void openInWord()}
            disabled={!doc}
          >
            Open in Word
          </button>
        </div>
      </header>
      {changedOutside && doc ? (
        <div
          className="changed-outside"
          role="alertdialog"
          aria-label="Changed outside the app"
        >
          <p>
            {doc.name} was changed outside the app while you had unsaved edits.
            Whose do you keep? The other is kept as a copy beside it.
          </p>
          <div className="form-buttons">
            <button type="button" onClick={() => void save("mine")}>
              Keep my edits
            </button>
            <button type="button" onClick={() => void save("theirs")}>
              Keep the file as changed
            </button>
          </div>
        </div>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
      {note ? <p className="saved">{note}</p> : null}
      <div className="word-body">
        <div className="word-page">
          {doc === null ? (
            <p className="empty">Opening the document…</p>
          ) : (
            <DocxEditor
              key={loads}
              ref={ref}
              document={doc.bytes}
              mode="edit"
              fonts={fonts}
              author="You"
              onChange={(c) => {
                if (!c.source) setUnsaved(true);
              }}
            />
          )}
        </div>
        <aside className="word-claims" aria-label="Claims">
          <h3>Claims</h3>
          {!doc || doc.claims.length === 0 ? (
            <p className="empty">
              No claim of the app's is anchored in this document.
            </p>
          ) : (
            <ol>
              {doc.claims.map((c) => (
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
});

export default WorkingEditor;
