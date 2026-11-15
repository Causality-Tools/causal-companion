import { forwardRef, useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from "react";
import { DocxEditor, useFonts, type DocxEditorRef } from "@docx-editor.dev/react";
import { packagedFonts } from "@docx-editor.dev/fonts";
import "@docx-editor.dev/core/styles/editor.css";
import "@docx-editor.dev/react/styles.css";
import { commands, events, type AnswerInsertView, type CitationView, type ClaimStateView, type Failure, type KeepView, type OpenFileView, type WrittenView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { ClaimsMargin, type Highlighter, type MarginClaim } from "./ClaimsMargin";
import { OWN_AUTHOR, OWN_TRACKED, THEIR_TEXT_EVENT, TheirText } from "./TheirText";
import { REVIEW_MODULES, ReviewMargin, Reviewing, Unresolved, useReviewing, type ReviewEngine } from "./Review";
import { bookmarkNames, insertAnswer, sectionAt, type InsertEngine, type InsertOutcome } from "./insertAnswer";
import { proposeEdit, proposeReview, proposeSection, readOpenFile, type ChangeEngine, type ChangeOutcome } from "./companionChange";

/** Why a formatted paste came in as plain text, in the person's words (S180). */
export function pastedWhy(reason: string): string {
  switch (reason) {
    case "not-here":
      return "formatting is kept only in the body of the document";
    case "too-large":
      return "its formatting was too large to read";
    case "refused":
      return "its formatting could not be put in here";
    default:
      return "its formatting could not be read";
  }
}

/** How often the window asks the core whether the file changed outside the app. */
export const STAMP_EVERY_MS = 5000;

/** The editor's fonts, from the app's own bundled files through the core; nothing is fetched (S084). */
async function bundledFont(input: RequestInfo | URL): Promise<Response> {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  const file = decodeURIComponent(url.split("/").pop() ?? "");
  const r = await commands.editorFont(file);
  return r.status === "ok" ? new Response(new Uint8Array(r.data)) : new Response(null, { status: 404 });
}

export type WorkingEditorHandle = {
  /** Saves; whether it saved. */
  save: () => Promise<boolean>;
  /** Scrolls the editor to a heading of the outline. */
  scrollTo: (blockId: string) => void;
  /** Whether the person has clicked or typed in the document since it opened (S166). */
  placed: () => boolean;
  /** The document's bookmarks now, unsaved ones included, for the core to number past. */
  bookmarkNames: () => string[];
  /** Puts a planned answer in at the cursor or over the section under it; `sources` by bookmark, for the margin. */
  insertAnswer: (plan: AnswerInsertView, mode: "cursor" | "section", sources: Record<string, CitationView[]>) => InsertOutcome;
  /** The open file as a turn is told it (S194); null until the editor is ready. */
  openFile: () => OpenFileView | null;
  /** The Companion's change to the open document as tracked changes under its name (S195, S196). */
  propose: (written: WrittenView, how: { edit: string } | "section" | "review", why: string) => ChangeOutcome;
};

export type OutlineItem = { text: string; level: number; blockId: string };

export type WorkingEditorState = {
  name: string;
  unsaved: boolean;
  outline: OutlineItem[];
  /** The heading of the section the cursor is in, for Replace <section> (S166); null outside one. */
  section: string | null;
  /** "Pasted as plain text: <why>", until the next edit (S180). */
  notice?: string | null;
  /** The text selected now, which a turn reads as "this" (S194); empty when nothing is. */
  selection?: string;
  /** The selection's words changed while focus was away from the page, so it is no longer read (S255). */
  selectionChanged?: boolean;
};

type Opened = { name: string; bytes: Uint8Array; stamp: string; claims: ClaimStateView[] };

type Props = {
  project: string;
  /** The window's theme, which the editor's own chrome follows; the page stays as Word shows it. */
  dark?: boolean;
  onState?: (s: WorkingEditorState) => void;
  /** The Working Document could not be opened (gone, damaged): the centre says so, with Choose another. */
  onCannotOpen?: (f: Failure) => void;
  /** A claim's source, chosen in the margin, opens over the Companion pane (S166). */
  onOpenCitation?: (c: CitationView) => void;
  /** The page's width in px, each time it changes (S252). */
  onPageWidth?: (px: number) => void;
  /** Whether a margin shows beside the page, the review rail or the claims (S270), each time that changes. */
  onMargins?: (shown: boolean) => void;
};

/**
 * The Working Document in eigenpal's editor, a full page wide in the centre, saved into itself like Word (S163,
 * S164, ADR 0085). Save and ⌘S hand the bytes to the core with the stamp of the file as it was opened; the core
 * writes it through a temporary file and reads its claims again. A change made to the file outside the app is
 * noticed: with nothing unsaved it is read again and said; with unsaved edits the person chooses whose to keep,
 * the other kept as a copy. Closing the window or quitting with unsaved edits is asked about by the core, which
 * tells this view to save. Its name, its state and its outline go up to the toolbar and the project pane.
 * Tracked changes by anyone but the person, another party's or the app's own, are reviewed in the margin, a card
 * each with Accept and Reject (S178); while one that can be decided here is pending the person's edits, and an
 * answer put in, are tracked as theirs, so an edit inside their change is the person's own change beside it. An
 * edit that would still change their tracked text is refused by the editor, and this view says why, with Open
 * in Word (S090); the core's refusal of a save that wrote into it stays behind it.
 */
const WorkingEditor = forwardRef<WorkingEditorHandle, Props>(function WorkingEditor({ project, dark = false, onState, onCannotOpen, onOpenCitation, onPageWidth, onMargins }, handle) {
  const ref = useRef<DocxEditorRef>(null);
  const fonts = useFonts(useMemo(() => packagedFonts({ fetcher: bundledFont as typeof fetch }), []));
  const [doc, setDoc] = useState<Opened | null>(null);
  const [unsaved, setUnsaved] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [changedOutside, setChangedOutside] = useState(false);
  // Bumped each time the file is read from disk, so the editor loads it afresh; a save keeps the editor.
  const [loads, setLoads] = useState(0);
  const [outline, setOutline] = useState<OutlineItem[]>([]);
  const [section, setSection] = useState<string | null>(null);
  const [selection, setSelection] = useState("");
  // A formatted paste that came in plain, said until the next edit (S180). The editor says so before the plain
  // text goes in, so the paste's own change is let pass.
  const [notice, setNotice] = useState<string | null>(null);
  const pasteToCome = useRef(false);
  const stopPasted = useRef<(() => void) | null>(null);
  // An edit the editor refused because it fell in another party's tracked text, said with Word one click away
  // until the next edit (S090).
  const [theirs, setTheirs] = useState(false);
  const stopTheirs = useRef<(() => void) | null>(null);
  // Their tracked changes still to decide, and the last decision the editor refused (S178).
  const review = useReviewing();
  const resetReview = review.reset;
  // Claims put in since the file was opened or saved: shown in the margin until the core reads them back.
  const [inserted, setInserted] = useState<MarginClaim[]>([]);
  // Rises with each change, so the margin finds its claims again.
  const [tick, setTick] = useState(0);
  const placed = useRef(false);
  const [page, setPage] = useState<HTMLDivElement | null>(null);
  // The page's width as its margins come and go (S252), so the window can keep it readable.
  const widthSeen = useRef(onPageWidth);
  widthSeen.current = onPageWidth;
  useEffect(() => {
    if (!page || typeof ResizeObserver === "undefined") return;
    const seen = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width;
      if (width !== undefined) widthSeen.current?.(width);
    });
    seen.observe(page);
    return () => seen.disconnect();
  }, [page]);
  // Whether a margin is drawn beside the page (S270): the rail and the claims come and go as its siblings.
  const marginsSeen = useRef(onMargins);
  marginsSeen.current = onMargins;
  useEffect(() => {
    const body = page?.parentElement;
    if (!body || typeof MutationObserver === "undefined") return;
    const tell = () => marginsSeen.current?.(body.querySelector(":scope > .word-review, :scope > .word-claims") !== null);
    const kids = new MutationObserver(tell);
    kids.observe(body, { childList: true });
    tell();
    return () => {
      kids.disconnect();
      marginsSeen.current?.(false);
    };
  }, [page]);
  // The latest values, for the timer and the events, which outlive a render.
  const live = useRef({ doc, unsaved });
  live.current = { doc, unsaved };

  // The editor, as it said it was ready: its outline is read from it after each change.
  type Engine = Partial<InsertEngine> &
    Highlighter & {
      scrollToBlock?: (id: string, o?: object) => boolean;
      on?: (event: string, handler: () => void) => () => void;
      /** The editor's own pin on the selection, drawn while focus is elsewhere (S255). */
      retainSelection?: () => unknown;
      releaseSelection?: (pin: never) => void;
    };
  const engine = useRef<Engine | null>(null);
  const [ready, setReady] = useState<Engine | null>(null);
  const stopSelection = useRef<(() => void) | null>(null);
  // The selection kept drawn while focus is away from the page (S255): the editor's pin and the words it held.
  // Once those words change the selection is dropped, and no turn reads one until the person selects again.
  const kept = useRef<{ pin: unknown; text: string } | null>(null);
  const dropped = useRef(false);
  const [selectionChanged, setSelectionChanged] = useState(false);
  const selectedNow = () => {
    try {
      const s = engine.current?.query?.({ type: "selectedText" } as never) as unknown;
      return typeof s === "string" ? s : "";
    } catch {
      return "";
    }
  };
  const letGo = () => {
    const k = kept.current;
    kept.current = null;
    if (k?.pin != null) engine.current?.releaseSelection?.(k.pin as never);
  };
  const keepSelection = () => {
    letGo();
    const text = selectedNow();
    if (!text.trim() || dropped.current) return;
    kept.current = { pin: engine.current?.retainSelection?.() ?? null, text };
  };
  // After a change or a move of the selection while it is kept: the same words are pinned again where they
  // now are; other words mean what the composer said it would read is gone.
  const checkKept = () => {
    const k = kept.current;
    if (!k) return;
    if (selectedNow() === k.text) return keepSelection();
    letGo();
    dropped.current = true;
    setSelectionChanged(true);
    setSelection("");
  };
  const backInThePage = () => {
    letGo();
    if (!dropped.current) return;
    dropped.current = false;
    setSelectionChanged(false);
    readSection();
  };
  const readSection = () => {
    const e = engine.current;
    if (!e?.query || !e.snapshot || !e.getOutline) return setSection(null);
    try {
      setSection(sectionAt(e as InsertEngine)?.heading ?? null);
    } catch {
      setSection(null);
    }
    if (kept.current) return checkKept();
    setSelection(dropped.current ? "" : selectedNow());
  };
  const readOutline = () => {
    const items = (engine.current ?? ref.current?.getEditor?.())?.getOutline?.() ?? [];
    setOutline(items.map((h) => ({ text: h.text, level: h.level, blockId: h.blockId })));
  };

  const open = useCallback(
    (said?: string) =>
      commands
        .openWorkingDocument(project)
        .then((r) => {
          if (r.status !== "ok") {
            onCannotOpen?.(r.error);
            return setFailure(r.error);
          }
          setDoc({ name: r.data.name, bytes: new Uint8Array(r.data.bytes), stamp: r.data.stamp, claims: r.data.claims });
          setInserted([]);
          setTheirs(false);
          resetReview();
          placed.current = false;
          setLoads((n) => n + 1);
          setUnsaved(false);
          setChangedOutside(false);
          setNote(said ?? null);
        })
        .catch((e: unknown) => setFailure(notAnswering("The Working Document could not be opened", e))),
    [project, onCannotOpen, resetReview],
  );

  const openInWord = useCallback(
    () =>
      void commands
        .openWorkingInWord(project)
        .then((r) => (r.status === "error" ? setFailure(r.error) : undefined))
        .catch((e: unknown) => setFailure(notAnswering("Word could not be opened", e))),
    [project],
  );

  useEffect(() => {
    setDoc(null);
    setFailure(null);
    void open();
  }, [open]);

  useEffect(() => {
    if (doc) onState?.({ name: doc.name, unsaved, outline, section, notice, selection, selectionChanged });
    void commands.setUnsaved(doc && unsaved ? doc.name : null).catch(() => undefined);
  }, [doc, unsaved, outline, section, notice, selection, selectionChanged, onState]);
  useEffect(() => () => void commands.setUnsaved(null).catch(() => undefined), []);
  useEffect(
    () => () => {
      stopSelection.current?.();
      stopPasted.current?.();
      stopTheirs.current?.();
    },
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
      const r = await commands.saveWorkingDocument(project, Array.from(new Uint8Array(buf)), current.stamp, keep);
      if (r.status !== "ok") {
        if (r.error.problem === "app/changed-outside") setChangedOutside(true);
        else setFailure(r.error);
        return false;
      }
      if (keep === "theirs") {
        await open(`Kept the file as it was changed; your edits are in ${r.data.kept ?? "a copy beside it"}.`);
        return true;
      }
      setDoc({ ...current, stamp: r.data.stamp, claims: r.data.claims });
      // The core read the claims put in back from the saved file, with their sources.
      setInserted((ins) => ins.filter((c) => !r.data.claims.some((k) => k.bookmark === c.key)));
      setUnsaved(false);
      setChangedOutside(false);
      setNote(r.data.kept ? `Saved. The file as it was changed is kept as ${r.data.kept}.` : null);
      return true;
    },
    [project, open],
  );

  useImperativeHandle(
    handle,
    () => ({
      save: () => save(),
      scrollTo: (blockId: string) => {
        (engine.current ?? ref.current?.getEditor?.())?.scrollToBlock?.(blockId, { block: "start" });
      },
      placed: () => placed.current,
      bookmarkNames: () => {
        const e = engine.current;
        return e?.query ? bookmarkNames(e as InsertEngine) : [];
      },
      insertAnswer: (plan, mode, sources) => {
        const e = engine.current;
        if (!e?.exec || !e.query || !e.beginHistoryGroup) return { ok: false, words: "The editor is not ready yet." };
        const out = insertAnswer(e as InsertEngine, plan, mode, placed.current);
        if (out.ok)
          setInserted((ins) => [
            ...ins,
            ...plan.anchors.map((a) => ({ key: a.name, text: a.text, state: "standing", sources: sources[a.name] ?? [] })),
          ]);
        return out;
      },
      openFile: () => {
        const e = engine.current;
        const name = live.current.doc?.name;
        if (!e?.query || !e.getOutline || !e.snapshot || !name) return null;
        try {
          const file = readOpenFile(e as InsertEngine, name);
          // A selection whose words changed while it was kept is not read (S255).
          return dropped.current ? { ...file, selection: "" } : file;
        } catch {
          return null;
        }
      },
      propose: (written, how, why) => {
        const e = engine.current as Partial<ChangeEngine> | null;
        if (!e?.exec || !e.query || !e.beginHistoryGroup || !e.getReviewItems || !e.addComment || !e.setEditingMode)
          return { ok: false, words: "The editor is not ready yet, so nothing was changed." };
        const out =
          how === "section"
            ? proposeSection(e as ChangeEngine, written, why)
            : how === "review"
              ? proposeReview(e as ChangeEngine, written)
              : proposeEdit(e as ChangeEngine, how.edit, written, why);
        if (out.ok) setUnsaved(true);
        return out;
      },
    }),
    [save],
  );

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
          else void open(`${current.name} was changed outside the app, and read again.`);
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

  return (
    <section className="working-editor" aria-label={doc ? `Working Document: ${doc.name}` : "Working Document"}>
      <header className="editor-strip">
        <span className={unsaved ? "save-state unsaved" : "save-state"} role="status">
          {doc ? (unsaved ? "Unsaved changes" : "Saved") : ""}
        </span>
        <button type="button" onClick={() => void save()} disabled={!doc} aria-keyshortcuts="Meta+S">
          Save
        </button>
      </header>
      {changedOutside && doc ? (
        <div className="changed-outside" role="alertdialog" aria-label="Changed outside the app">
          <p>
            {doc.name} was changed outside the app while you had unsaved edits. Whose do you keep? The other is kept as a
            copy beside it.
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
      {doc ? <Reviewing pending={review.pending} /> : null}
      {theirs && doc ? <TheirText onOpenInWord={openInWord} /> : null}
      {review.unresolved && doc ? <Unresolved words={review.unresolved} onOpenInWord={openInWord} /> : null}
      <div className="word-body">
        <div
          className="word-page"
          ref={setPage}
          onPointerDownCapture={() => (placed.current = true)}
          onKeyDownCapture={() => (placed.current = true)}
          onBlur={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node | null)) keepSelection();
          }}
          onFocus={backInThePage}
        >
          {doc === null ? (
            <p className="empty">{failure ? "" : "Opening the document…"}</p>
          ) : (
            <DocxEditor
              key={loads}
              ref={ref}
              document={doc.bytes}
              mode={review.mode}
              modules={REVIEW_MODULES}
              fonts={fonts}
              author={OWN_AUTHOR}
              contentLockPolicy={OWN_TRACKED}
              title={doc.name}
              menu={false}
              onSave={() => void save()}
              colorMode={dark ? "dark" : "light"}
              onReady={(ed) => {
                engine.current = ed as unknown as Engine;
                setReady(engine.current);
                stopSelection.current?.();
                stopSelection.current = engine.current.on?.("selectionChange", readSection) ?? null;
                stopPasted.current?.();
                stopPasted.current =
                  (engine.current.on as ((event: string, handler: (e: { reason: string }) => void) => () => void) | undefined)?.(
                    "pastedPlain",
                    (e) => {
                      pasteToCome.current = true;
                      setNotice(`Pasted as plain text: ${pastedWhy(e.reason)}.`);
                    },
                  ) ?? null;
                stopTheirs.current?.();
                stopTheirs.current = engine.current.on?.(THEIR_TEXT_EVENT, () => setTheirs(true)) ?? null;
                readOutline();
                readSection();
              }}
              onChange={(c) => {
                if (!c.source) setUnsaved(true);
                if (!c.source) setTheirs(false);
                if (!c.source) review.setUnresolved(null);
                if (pasteToCome.current) pasteToCome.current = false;
                else if (!c.source) setNotice(null);
                readOutline();
                checkKept();
                setTick((t) => t + 1);
              }}
            />
          )}
        </div>
        <ReviewMargin
          engine={doc ? (ready as unknown as ReviewEngine | null) : null}
          onPending={review.setPending}
          onUnresolved={review.setUnresolved}
          onOpenInWord={openInWord}
        />
        <ClaimsMargin
          engine={ready}
          page={page}
          tick={tick}
          onOpenCitation={onOpenCitation}
          onScrollTo={(blockId) => engine.current?.scrollToBlock?.(blockId, { block: "center" })}
          claims={[
            ...(doc?.claims ?? []).map((c) => ({ key: c.bookmark || c.id, text: c.text ?? null, state: c.state, sources: c.sources ?? [] })),
            ...inserted.filter((c) => !(doc?.claims ?? []).some((k) => k.bookmark === c.key)),
          ]}
        />
      </div>
    </section>
  );
});

export default WorkingEditor;
