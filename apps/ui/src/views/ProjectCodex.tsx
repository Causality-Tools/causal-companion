import { useEffect, useRef, useState } from "react";
import { commands, type CodexAct, type CodexHitView, type CodexPageView, type Failure, type WikiFolderView_Serialize } from "../bindings";
import { CodexPage } from "./CodexView";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { useLiveWiki } from "./useLiveWiki";
import { WikiEditor } from "./WikiEditor";
import { WikiTree, WikiWriting } from "./WikiTree";
import type { WikiPageTold, WikiTelling } from "./wikiBuild";

/**
 * A page to open from elsewhere in the window (S062): by its path, as a citation's source page or a step's page is,
 * or a graph node's, whose thing's page the core finds. `n` counts the openings, so the same one opens again.
 */
export type CodexOpen = ({ path: string } | { node: string; label: string }) & { n: number };

/**
 * Where the project's Wiki is kept (ADR 0121, S336): asked as the view opens and again as a map ends, never
 * while one runs. The core then keeps the pages as Markdown files in a `wiki` folder in the Working Folder and
 * brings its list up to that folder, so a page changed in another editor is listed as it stands; `reads` counts
 * the readings that changed the list, so the tree is read again. A reading that fails says so.
 */
function useWikiFolder(project: string, mapping: boolean) {
  const [kept, setKept] = useState<WikiFolderView_Serialize | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [reads, setReads] = useState(0);
  useEffect(() => {
    if (mapping) return;
    let live = true;
    commands
      .wikiFolder(project)
      .then((r) => {
        if (!live) return;
        if (r.status !== "ok") return setFailure(r.error);
        setFailure(null);
        setKept(r.data);
        if (r.data.changed) setReads((n) => n + 1);
      })
      .catch((e: unknown) => live && setFailure(notAnswering("The Wiki's folder could not be read", e)));
    return () => {
      live = false;
    };
  }, [project, mapping]);
  return { kept, failure, reads };
}

/** Where the Wiki's pages are kept, in the core's words, and what the person should know about their files. */
function WikiFolder({ kept }: { kept: WikiFolderView_Serialize }) {
  return (
    <section className="wiki-folder muted small" aria-label="The Wiki's folder">
      <p>{kept.words}</p>
      {kept.notes && kept.notes.length > 0 ? (
        <ul aria-label="About its files">
          {kept.notes.map((n) => (
            <li key={n}>{n}</li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}

/**
 * The selected project's Wiki: the tree from codex_tree, and beside it a page from codex_page when one is opened
 * (S438), each with its own scroll, so a page opens at its top wherever the tree stands. In a centre too narrow for
 * both, the page takes the tree's place until the person goes back to it. It opens on the project's front page when
 * the core names one, unless it was opened at another page.
 *
 * While a map writes the Wiki the tree grows here as it does in the build view (S299): `telling` is what the map
 * has told, drawn over the tree, which is read again as each page is done and when `refresh` changes, as a map
 * ends. The view is never built again for it: the page that is open stays open, read again where the map has
 * just written it, and the front page is opened only the once, as the view first appears.
 */
export function ProjectCodex({
  project,
  openAt = null,
  telling,
  mapping = false,
  refresh = 0,
}: {
  project: string;
  openAt?: CodexOpen | null;
  /** What a running map has told of this project's Wiki. */
  telling?: WikiTelling;
  /** A map of this project is running. */
  mapping?: boolean;
  /** Counts finished maps: a new count reads the tree again, in place. */
  refresh?: number;
}) {
  const { kept, failure: unkept, reads } = useWikiFolder(project, mapping);
  // Pages the person saved here (S216): each reads the tree again, in place.
  const [saves, setSaves] = useState(0);
  const { build, tree, failure: unread, folders } = useLiveWiki(project, telling, mapping, refresh + reads + saves);
  // The editor, when it is open: a new page, or a page of the person's as its file holds it.
  const [editing, setEditing] = useState<{ kind: "new" } | { kind: "edit"; path: string; title: string; text: string } | null>(null);
  const [unsaved, setUnsaved] = useState<Failure | null>(null);
  const [saving, setSaving] = useState(false);
  const [page, setPage] = useState<CodexPageView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [said, setSaid] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<CodexHitView[] | null>(null);
  // Where there is no room for both, whether the tree is shown and not the page that is open.
  const [listing, setListing] = useState(false);
  // Whether a page was asked for from elsewhere, so the front page does not open over it.
  const asked = useRef(openAt !== null);

  // The map's telling of the open page that its text was last read after, so a later one reads it again.
  const readAfter = useRef<WikiPageTold | undefined>(undefined);

  const open = (path: string) => {
    setFailure(null);
    setSaid(null);
    setListing(false);
    readAfter.current = telling?.get(project).pages[path];
    commands
      .codexPage(project, path)
      .then((r) => (r.status === "ok" ? setPage(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The page could not be opened", e)));
  };

  // A graph node's thing has a page only when the living wiki gave it one: otherwise the tree stays, saying so.
  const openNode = (node: string, label: string) => {
    setFailure(null);
    setSaid(null);
    setListing(false);
    commands
      .codexNodePage(project, node)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        if (r.data) return setPage(r.data);
        setPage(null);
        setSaid(`${label} has no Wiki page of its own: the wiki gives one only to the best-connected things on the map.`);
      })
      .catch((e: unknown) => setFailure(notAnswering("The page could not be opened", e)));
  };

  // The front page opens once, as the tree is first read, unless another page was asked for.
  const opened = useRef(false);
  useEffect(() => {
    if (!tree || opened.current) return;
    opened.current = true;
    if (tree.front && !asked.current) open(tree.front);
  }, [tree]);

  // The open page, written again by the running map, is read again where it stands: it stays open, and a read
  // that fails says so and leaves the page as it was.
  const rewritten = page ? build.pages[page.path] : undefined;
  useEffect(() => {
    if (!page || rewritten?.state !== "written" || rewritten === readAfter.current) return;
    readAfter.current = rewritten;
    const path = page.path;
    commands
      .codexPage(project, path)
      .then((r) => (r.status === "ok" ? setPage((p) => (p?.path === path ? r.data : p)) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The page could not be read again", e)));
  }, [rewritten]);

  useEffect(() => {
    if (openAt === null) return;
    asked.current = true;
    setHits(null);
    if ("path" in openAt) open(openAt.path);
    else openNode(openAt.node, openAt.label);
  }, [openAt?.n]);

  // The person's typed act is kept beside the page by the core, which hands the page back as it now reads (S057).
  const annotate = (act: CodexAct, text: string) => {
    if (!page) return;
    setFailure(null);
    commands
      .annotateCodexPage(project, page.path, act, text)
      .then((r) => (r.status === "ok" ? setPage(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The note could not be kept", e)));
  };

  // Edit opens the person's own page as its file holds it (S216); a page that is not theirs says why.
  const edit = () => {
    if (!page) return;
    const { path, title } = page;
    setFailure(null);
    commands
      .wikiPageSource(project, path)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setUnsaved(null);
        setEditing({ kind: "edit", path, title, text: r.data.text });
      })
      .catch((e: unknown) => setFailure(notAnswering("The page could not be opened for editing", e)));
  };

  // Save hands the text to the core, which writes the page's file and hands the page back as it now reads.
  // A save refused or failed says why beside the fields, and the editor keeps what was typed.
  const save = (title: string, text: string) => {
    if (!editing) return;
    setSaving(true);
    setUnsaved(null);
    (editing.kind === "new" ? commands.writeWikiPage(project, title, text) : commands.saveWikiPage(project, editing.path, text))
      .then((r) => {
        if (r.status !== "ok") return setUnsaved(r.error);
        setPage(r.data);
        setHits(null);
        setEditing(null);
        setSaves((n) => n + 1);
      })
      .catch((e: unknown) => setUnsaved(notAnswering("The page could not be saved", e)))
      .finally(() => setSaving(false));
  };

  // Search finds pages by their words (S062); an empty query shows the tree again.
  const search = (e: React.FormEvent) => {
    e.preventDefault();
    setFailure(null);
    setListing(true);
    if (query.trim() === "") return setHits(null);
    commands
      .codexSearch(project, query)
      .then((r) => (r.status === "ok" ? setHits(r.data) : setFailure(r.error)))
      .catch((err: unknown) => setFailure(notAnswering("The Wiki could not be searched", err)));
  };

  if (!tree && !failure && !unread) return <p className="empty side-empty">Loading the Wiki…</p>;
  if (editing)
    return (
      <div className="project-codex">
        <WikiEditor
          key={editing.kind === "edit" ? editing.path : "new"}
          page={editing.kind === "new" ? editing : { kind: "edit", title: editing.title, text: editing.text }}
          failure={unsaved}
          saving={saving}
          onSave={save}
          onLeave={() => setEditing(null)}
        />
      </div>
    );
  const entries = hits ? (
    <>
      <button type="button" className="codex-back" onClick={() => setHits(null)}>
        Every page
      </button>
      {hits.length === 0 ? (
        <p className="empty">No Wiki page holds “{query}”.</p>
      ) : (
        <ul className="codex-hits" aria-label="Pages found">
          {hits.map((h) => (
            <li key={h.path}>
              <button type="button" className="codex-entry" aria-current={page?.path === h.path ? "page" : undefined} onClick={() => open(h.path)}>
                {h.title}
              </button>
              <span className="muted">{h.snippet}</span>
            </li>
          ))}
        </ul>
      )}
    </>
  ) : tree ? (
    <WikiTree folders={folders} onOpenPage={open} chosen={page?.path ?? null} folding={`wiki:${project}`} />
  ) : null;
  return (
    <div className="project-codex">
      {failure ? <FailureNotice failure={failure} /> : unread ? <FailureNotice failure={unread} /> : unkept ? <FailureNotice failure={unkept} /> : null}
      {said ? (
        <p role="status" className="muted">
          {said}
        </p>
      ) : null}
      {/* Above both, so a page can be looked for, and a new one started, from any page (S216). */}
      <form className="codex-search" role="search" aria-label="Search the Wiki" onSubmit={search}>
        <input aria-label="Search the Wiki" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search the Wiki" />
        <button type="submit">Search</button>
        {mapping ? null : (
          <button
            type="button"
            onClick={() => {
              setUnsaved(null);
              setEditing({ kind: "new" });
            }}
          >
            New page
          </button>
        )}
      </form>
      <div className={`codex-panes${page ? " with-page" : ""}${page && !listing ? " page-first" : ""}`}>
        <div className="codex-side">
          <WikiWriting build={build} mapping={mapping} />
          {entries}
          {kept ? <WikiFolder kept={kept} /> : null}
        </div>
        {/* Each page is its own, so it opens at its top and a note half written stays with the page it is for. */}
        {page ? <CodexPage key={page.path} page={page} onBack={() => setListing(true)} onAnnotate={annotate} onEdit={mapping ? undefined : edit} /> : null}
      </div>
    </div>
  );
}
