import { useEffect, useState } from "react";
import { commands, type CodexAct, type CodexHitView, type CodexPageView, type CodexTree, type Failure } from "../bindings";
import { CodexView } from "./CodexView";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** The selected project's Codex: the tree from codex_tree, and a page from codex_page when one is opened. */
export function ProjectCodex({ project }: { project: string }) {
  const [tree, setTree] = useState<CodexTree | null>(null);
  const [page, setPage] = useState<CodexPageView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<CodexHitView[] | null>(null);

  useEffect(() => {
    let live = true;
    commands
      .codexTree(project)
      .then((r) => {
        if (!live) return;
        if (r.status === "ok") setTree(r.data);
        else setFailure(r.error);
      })
      .catch((e: unknown) => live && setFailure(notAnswering("The Codex could not be loaded", e)));
    return () => {
      live = false;
    };
  }, [project]);

  const open = (path: string) => {
    setFailure(null);
    commands
      .codexPage(project, path)
      .then((r) => (r.status === "ok" ? setPage(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The page could not be opened", e)));
  };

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
