import { useEffect, useState } from "react";
import { commands, type CitationView, type Failure, type GraphSlice } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { GraphPanel } from "./GraphPanel";

/** How many nodes the side panel asks for. */
const LIMIT = 200;

/**
 * The selected project's graph, loaded from the core; evidence opens through the citation event. `grown`
 * changes while a map extracts, and the graph is read again in place, so it grows as nodes and edges are
 * stored (S046).
 */
export function ProjectGraph({
  project,
  onOpenEvidence,
  onOpenStep,
  onOpenNodePage,
  grown = 0,
}: {
  project: string;
  onOpenEvidence: (c: CitationView) => void;
  /** Opens a step of the work view at its place in its turn's step list (S061). */
  onOpenStep?: (run: string, step: number) => void;
  /** Opens the Codex page of a node's thing (S062). */
  onOpenNodePage?: (node: string, label: string) => void;
  grown?: number;
}) {
  const [slice, setSlice] = useState<GraphSlice | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);

  useEffect(() => {
    let live = true;
    commands
      .graphSlice(project, null, LIMIT)
      .then((r) => {
        if (!live) return;
        if (r.status === "ok") setSlice(r.data);
        else setFailure(r.error);
      })
      .catch((e: unknown) => live && setFailure(notAnswering("The graph could not be loaded", e)));
    return () => {
      live = false;
    };
  }, [project, grown]);

  if (failure) return <FailureNotice failure={failure} />;
  if (!slice) return <p className="empty side-empty">Loading the graph…</p>;
  const ignore = () => undefined;
  return (
    <GraphPanel
      slice={slice}
      project={project}
      onSelectNode={ignore}
      onSelectEdge={ignore}
      onOpenEvidence={onOpenEvidence}
      onOpenStep={onOpenStep}
      onOpenNodePage={onOpenNodePage}
    />
  );
}
