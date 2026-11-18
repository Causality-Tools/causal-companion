import { useEffect, useRef, useState } from "react";
import { commands, type CodexAct, type CodexHitView, type CodexPageView, type Failure } from "../bindings";
import { CodexView } from "./CodexView";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { useLiveWiki } from "./useLiveWiki";
import { WikiWriting } from "./WikiTree";
import type { WikiPageTold, WikiTelling } from "./wikiBuild";

/**
 * A page to open from elsewhere in the window (S062): by its path, as a citation's source page or a step's page is,
 * or a graph node's, whose thing's page the core finds. `n` counts the openings, so the same one opens again.
 */
export type CodexOpen = ({ path: string } | { node: string; label: string }) & { n: number };

/**
 * The selected project's Wiki: the tree from codex_tree, and a page from codex_page when one is opened. It opens on
 * the project's front page when the core names one, unless it was opened at another page.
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
  const { build, tree, failure: unread, folders } = useLiveWiki(project, telling, mapping, refresh);
  const [page, setPage] = useState<CodexPageView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [said, setSaid] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<CodexHitView[] | null>(null);
  // Whether a page was asked for from elsewhere, so the front page does not open over it.
  const asked = useRef(openAt !== null);

  // The map's telling of the open page that its text was last read after, so a later one reads it again.
  const readAfter = useRef<WikiPageTold | undefined>(undefined);

  const open = (path: string) => {
    setFailure(null);
    setSaid(null);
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

  // Search finds pages by their words (S062); an empty query shows the tree again.
  const search = (e: React.FormEvent) => {
    e.preventDefault();
    setFailure(null);
    if (query.trim() === "") return setHits(null);
    commands
      .codexSearch(project, query)
      .then((r) => (r.status === "ok" ? setHits(r.data) : setFailure(r.error)))
      .catch((err: unknown) => setFailure(notAnswering("The Wiki could not be searched", err)));
  };

  if (!tree && !failure && !unread) return <p className="empty side-empty">Loading the Wiki…</p>;
  return (
    <div className="project-codex">
      {failure ? <FailureNotice failure={failure} /> : unread ? <FailureNotice failure={unread} /> : null}
      {page ? null : <WikiWriting build={build} mapping={mapping} />}
      {said ? (
        <p role="status" className="muted">
          {said}
        </p>
      ) : null}
      {page ? null : (
        <form className="codex-search" role="search" aria-label="Search the Wiki" onSubmit={search}>
          <input aria-label="Search the Wiki" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search the Wiki" />
          <button type="submit">Search</button>
        </form>
      )}
      {!page && hits ? (
        hits.length === 0 ? (
          <p className="empty">No Wiki page holds “{query}”.</p>
        ) : (
          <ul className="codex-hits" aria-label="Pages found">
            {hits.map((h) => (
              <li key={h.path}>
                <button type="button" className="codex-entry" onClick={() => open(h.path)}>
                  {h.title}
                </button>
                <span className="muted">{h.snippet}</span>
              </li>
            ))}
          </ul>
        )
      ) : tree ? (
        <CodexView tree={tree} folders={folders} page={page} onOpenPage={open} onBack={() => setPage(null)} onAnnotate={annotate} />
      ) : null}
    </div>
  );
}
