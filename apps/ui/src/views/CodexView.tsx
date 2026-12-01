import { useState } from "react";
import type { CodexAct, CodexAnnotationView, CodexBlock, CodexPageView, CodexTree } from "../bindings";
import { WikiTree } from "./WikiTree";
import { wikiRows, NO_WIKI_BUILD, type WikiFolderRows } from "./wikiBuild";
import { readingOf } from "./wikiReading";

export type CodexViewProps = {
  tree: CodexTree;
  /** The open page, or null to show the tree. */
  page: CodexPageView | null;
  onOpenPage: (path: string) => void;
  onBack: () => void;
  /** Keeps the person's typed act beside the open page (S057); without it the page shows its notes only. */
  onAnnotate?: (act: CodexAct, text: string) => void;
  /** The tree as a running map is writing it (S299), drawn in place of `tree` as it is kept. */
  folders?: WikiFolderRows[];
  /** Opens the page, when it is the person's own, in the editor (S216). */
  onEdit?: () => void;
};

/** The Wiki as a wiki: its folders and pages, or one page to read. A page a map writes is never changed here:
 * the person adds typed notes beside it instead; a page of their own has Edit (S216). While a map writes the
 * Wiki its tree fills in (S299). */
export function CodexView({ tree, page, onOpenPage, onBack, onAnnotate, folders, onEdit }: CodexViewProps) {
  if (page) return <CodexPage page={page} onBack={onBack} onAnnotate={onAnnotate} onEdit={onEdit} />;
  return <WikiTree folders={folders ?? wikiRows(tree, NO_WIKI_BUILD, false)} onOpenPage={onOpenPage} />;
}

type Group = { kind: "list"; items: string[] } | { kind: "block"; block: CodexBlock };

/** Folds runs of list items into one list; every other block stands alone. */
function groups(blocks: CodexBlock[]): Group[] {
  const out: Group[] = [];
  blocks.forEach((b) => {
    const last = out[out.length - 1];
    if (b.kind === "listItem" && last?.kind === "list") last.items.push(b.text);
    else if (b.kind === "listItem") out.push({ kind: "list", items: [b.text] });
    else out.push({ kind: "block", block: b });
  });
  return out;
}

/** An ISO 8601 date and time as "2026-11-04 23:10", the same on every clock and locale. */
function when(iso: string): string {
  return iso.replace("T", " ").slice(0, 16);
}

function Block({ block }: { block: CodexBlock }) {
  switch (block.kind) {
    case "heading":
      // The page title is the h2, so a page's own headings start one level below it.
      return block.level <= 1 ? <h3>{block.text}</h3> : block.level === 2 ? <h4>{block.text}</h4> : <h5>{block.text}</h5>;
    case "paragraph":
      return <p>{block.text}</p>;
    case "quote":
      return <blockquote>{block.text}</blockquote>;
    case "code":
      return (
        <pre>
          <code>{block.text}</code>
        </pre>
      );
    case "listItem":
      return <p>{block.text}</p>;
    case "diagram":
      // The window draws no diagram language: it says so and shows the source as written (S062).
      return (
        <figure className="codex-diagram">
          <figcaption role="note">This {block.language} diagram could not be drawn here; its source:</figcaption>
          <pre>
            <code>{block.source}</code>
          </pre>
        </figure>
      );
  }
}

/** The five typed acts, in the order they are offered, each with its button's words. */
const ACTS: { act: CodexAct; words: string; shown: string }[] = [
  { act: "confirm", words: "Confirm", shown: "Confirmed" },
  { act: "dispute", words: "Dispute", shown: "Disputed" },
  { act: "explain", words: "Explain", shown: "Explained" },
  { act: "exclude", words: "Exclude", shown: "Excluded" },
  { act: "note", words: "Note", shown: "Note" },
];

/** The person's notes beside a page: each typed act with who made it and when, and the acts as buttons. */
function Notes({ notes, onAnnotate }: { notes: CodexAnnotationView[]; onAnnotate?: (act: CodexAct, text: string) => void }) {
  const [draft, setDraft] = useState("");
  return (
    <section className="codex-notes" aria-label="Notes">
      <h3>Notes</h3>
      {notes.length === 0 ? (
        <p className="muted">No notes yet.</p>
      ) : (
        <ul aria-label="Notes on this page">
          {notes.map((n, i) => (
            <li key={i} className={`codex-note codex-note-${n.act}`}>
              <span className="tag">{ACTS.find((a) => a.act === n.act)?.shown ?? n.act}</span> {n.text}
              <span className="codex-meta">
                {" "}
                · {n.author}, {when(n.at)}
              </span>
            </li>
          ))}
        </ul>
      )}
      {onAnnotate ? (
        <div className="codex-annotate">
          <textarea
            aria-label="Your note"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            placeholder="Say why: a dispute keeps its reason"
            rows={2}
          />
          <div className="codex-acts" role="group" aria-label="Keep the note as">
            {ACTS.map((a) => (
              <button
                key={a.act}
                type="button"
                disabled={draft.trim() === ""}
                onClick={() => {
                  onAnnotate(a.act, draft);
                  setDraft("");
                }}
              >
                {a.words}
              </button>
            ))}
          </div>
        </div>
      ) : null}
    </section>
  );
}

function CodexPage({
  page,
  onBack,
  onAnnotate,
  onEdit,
}: {
  page: CodexPageView;
  onBack: () => void;
  onAnnotate?: (act: CodexAct, text: string) => void;
  onEdit?: () => void;
}) {
  // The page's own title heading is left out: the view names the page above it (round 2's look).
  const blocks = readingOf(page, true);
  return (
    <article className="codex-page" aria-label={`Wiki page: ${page.title}`}>
      <button type="button" className="codex-back" onClick={onBack}>
        Back to the Wiki
      </button>
      <h2>{page.title}</h2>
      {page.description ? <p className="codex-description">{page.description}</p> : null}
      <p className="codex-meta">
        {page.yours ? `Your page, as of ${when(page.asOf)}` : page.writtenByRun ? `Written by a map, as of ${when(page.asOf)}` : `As of ${when(page.asOf)}`}
        {page.yours && onEdit ? (
          <>
            {" · "}
            <button type="button" className="codex-back" onClick={onEdit}>
              Edit
            </button>
          </>
        ) : null}
      </p>
      {page.stale ? <p className="codex-stale">Out of date: {page.stale}</p> : null}
      {(page.blocks ?? []).length === 0 ? (
        <pre className="codex-raw">{page.bodyMd}</pre>
      ) : (
        <div className="codex-body">
          {groups(blocks).map((g, i) =>
            g.kind === "list" ? (
              <ul key={i}>
                {g.items.map((t, j) => (
                  <li key={j}>{t}</li>
                ))}
              </ul>
            ) : (
              <Block key={i} block={g.block} />
            ),
          )}
        </div>
      )}
      <Notes key={page.path} notes={page.annotations ?? []} onAnnotate={onAnnotate} />
    </article>
  );
}
