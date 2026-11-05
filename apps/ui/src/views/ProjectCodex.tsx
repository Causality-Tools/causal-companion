import { useEffect, useState } from "react";
import { commands, type CodexPageView, type CodexTree, type Failure } from "../bindings";
import { CodexView } from "./CodexView";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** The selected project's Codex: the tree from codex_tree, and a page from codex_page when one is opened. */
export function ProjectCodex({ project }: { project: string }) {
  const [tree, setTree] = useState<CodexTree | null>(null);
  const [page, setPage] = useState<CodexPageView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);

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

  if (!tree && !failure) return <p className="empty side-empty">Loading the Codex…</p>;
  return (
    <div className="project-codex">
      {failure ? <FailureNotice failure={failure} /> : null}
      {tree ? <CodexView tree={tree} page={page} onOpenPage={open} onBack={() => setPage(null)} /> : null}
    </div>
  );
}
