import { useEffect, useRef, useState } from "react";
import { commands, type CodexAct, type CodexHitView, type CodexPageView, type CodexTree, type Failure } from "../bindings";
import { CodexView } from "./CodexView";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * A page to open from elsewhere in the window (S062): by its path, as a citation's source page or a step's page is,
 * or a graph node's, whose thing's page the core finds. `n` counts the openings, so the same one opens again.
 */
export type CodexOpen = ({ path: string } | { node: string; label: string }) & { n: number };

/**
 * The selected project's Codex: the tree from codex_tree, and a page from codex_page when one is opened. It opens on
 * the project's front page when the core names one, unless it was opened at another page.
 */
export function ProjectCodex({ project, openAt = null }: { project: string; openAt?: CodexOpen | null }) {
  const [tree, setTree] = useState<CodexTree | null>(null);
  const [page, setPage] = useState<CodexPageView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [said, setSaid] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<CodexHitView[] | null>(null);
  // Whether a page was asked for from elsewhere, so the front page does not open over it.
  const asked = useRef(openAt !== null);

  const open = (path: string) => {
    setFailure(null);
    setSaid(null);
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
        setSaid(`${label} has no Codex page of its own: the wiki gives one only to the best-connected things on the map.`);
      })
      .catch((e: unknown) => setFailure(notAnswering("The page could not be opened", e)));
  };

  useEffect(() => {
    let live = true;
    commands
      .codexTree(project)
      .then((r) => {
        if (!live) return;
        if (r.status !== "ok") return setFailure(r.error);
        setTree(r.data);
        if (r.data.front && !asked.current) open(r.data.front);
      })
      .catch((e: unknown) => live && setFailure(notAnswering("The Codex could not be loaded", e)));
    return () => {
      live = false;
    };
  }, [project]);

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
      .catch((err: unknown) => setFailure(notAnswering("The Codex could not be searched", err)));
  };

  if (!tree && !failure) return <p className="empty side-empty">Loading the Codex…</p>;
  return (
    <div className="project-codex">
      {failure ? <FailureNotice failure={failure} /> : null}
      {said ? (
        <p role="status" className="muted">
          {said}
        </p>
      ) : null}
      {page ? null : (
        <form className="codex-search" role="search" aria-label="Search the Codex" onSubmit={search}>
          <input aria-label="Search the Codex" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search the Codex" />
          <button type="submit">Search</button>
        </form>
      )}
      {!page && hits ? (
        hits.length === 0 ? (
          <p className="empty">No Codex page holds “{query}”.</p>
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
        <CodexView tree={tree} page={page} onOpenPage={open} onBack={() => setPage(null)} onAnnotate={annotate} />
      ) : null}
    </div>
  );
}
