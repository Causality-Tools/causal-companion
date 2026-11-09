import { Component, lazy, Suspense, useState, type ReactNode } from "react";
import { GraphView, type GraphViewProps } from "./GraphView";
import { remember, remembered } from "./graphLayouts";

// three.js is large, so the 3D view loads only when the person asks for it.
const Graph3D = lazy(() => import("./Graph3D"));

/** The graph in the side panel: 2D by default, with a toggle to 3D (ADR 0051), the choice remembered per project. */
export function GraphPanel(props: GraphViewProps) {
  const key = `cc-graph-mode:${props.project ?? ""}`;
  const [mode, setModeNow] = useState<"2d" | "3d">(() => remembered(key, ["2d", "3d"] as const, "2d"));
  const setMode = (m: "2d" | "3d") => {
    setModeNow(m);
    if (props.project) remember(key, m);
  };
  if (props.slice.nodes.length === 0) return <GraphView {...props} />;
  return (
    <div className="graph-panel">
      <div className="graph-modes" role="group" aria-label="Graph view">
        <button type="button" aria-pressed={mode === "2d"} onClick={() => setMode("2d")}>
          2D
        </button>
        <button type="button" aria-pressed={mode === "3d"} onClick={() => setMode("3d")}>
          3D
        </button>
      </div>
      {mode === "2d" ? (
        <GraphView {...props} />
      ) : (
        <ThreeDFailed>
          <Suspense fallback={<p className="empty">Opening the 3D view…</p>}>
            <Graph3D {...props} />
          </Suspense>
        </ThreeDFailed>
      )}
    </div>
  );
}

/** Says so when the 3D view cannot be drawn, such as without WebGL; the 2D view stays one click away. */
class ThreeDFailed extends Component<{ children: ReactNode }, { failed: string | null }> {
  state = { failed: null as string | null };

  static getDerivedStateFromError(e: unknown) {
    return { failed: e instanceof Error ? e.message : String(e) };
  }

  render() {
    if (this.state.failed === null) return this.props.children;
    return (
      <p role="alert" className="failure">
        {`The 3D view could not be drawn on this computer (${this.state.failed}). The 2D view still works.`}
      </p>
    );
  }
}
