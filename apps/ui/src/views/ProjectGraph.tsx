import type { CitationView } from "../bindings";
import { CausesToCheck } from "./CausesToCheck";
import { FailureNotice } from "./FailureNotice";
import { GraphPanel } from "./GraphPanel";
import { useGraphFeed } from "./useGraphFeed";

/**
 * The selected project's graph, drawn from the core's feed (S295, ADR 0115); evidence opens through the citation
 * event. While `mapping` the feed is read on a short beat and each thing and link is added to what is drawn as
 * it is stored; when the map ends the view settles on the stored graph where it stands, never built again and
 * never "Loading". A read that fails is said above the graph, which stays as it was.
 */
export function ProjectGraph({
  project,
  onOpenEvidence,
  onOpenStep,
  onOpenNodePage,
  mapping = false,
}: {
  project: string;
  onOpenEvidence: (c: CitationView) => void;
  /** Opens a step of the work view at its place in its turn's step list (S061). */
  onOpenStep?: (run: string, step: number) => void;
  /** Opens the Wiki page of a node's thing (S062). */
  onOpenNodePage?: (node: string, label: string) => void;
  /** A map of this project is running: the graph grows with it. */
  mapping?: boolean;
}) {
  const { view, failure, choose, refresh } = useGraphFeed(project, mapping);

  if (!view) return failure ? <FailureNotice failure={failure} /> : <p className="empty side-empty">Loading the graph…</p>;
  return (
    <>
      {failure ? <FailureNotice failure={failure} /> : null}
      <CausesToCheck project={project} mapping={mapping} onOpenEvidence={onOpenEvidence} onAnswered={refresh} />
      <GraphPanel
        // Told by the core to start again from nothing, the view is built once more, and only then.
        key={view.epoch}
        slice={view.slice}
        hidden={view.hidden}
        growing={mapping}
        project={project}
        onSelectNode={choose}
        onSelectEdge={choose}
        onOpenEvidence={onOpenEvidence}
        onOpenStep={onOpenStep}
        onOpenNodePage={onOpenNodePage}
      />
    </>
  );
}
