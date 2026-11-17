import { Component, lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import { commands, type Failure, type WorkGraphView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { GraphView, type GraphViewProps } from "./GraphView";
import type { Layout } from "./graphLayouts";

// three.js is large, so the 3D view loads only when the person asks for it.
const Graph3D = lazy(() => import("./Graph3D"));

type Mode = "2d" | "3d" | "work";

/**
 * The graph in the side panel: 2D by default, with a toggle to 3D (ADR 0051) and the 3D view's layout, and one to the
 * work view (S061), the agent's own steps drawn over the map in 2D; the core keeps the choice for the project, so it
 * opens as it was left (S060).
 */
export function GraphPanel(props: GraphViewProps) {
  const [mode, setModeNow] = useState<Mode>("2d");
  const [layout, setLayoutNow] = useState<Layout>("gravity");
  const [work, setWork] = useState<WorkGraphView | null>(null);
  const [workFailure, setWorkFailure] = useState<Failure | null>(null);
  const { project } = props;
  useEffect(() => {
    if (!project) return;
    let live = true;
    commands
      .graphView(project)
      .then((r) => {
        if (!live || r.status !== "ok") return;
        setModeNow(r.data.mode === "3d" || r.data.mode === "work" ? r.data.mode : "2d");
        setLayoutNow(r.data.layout === "sphere" || r.data.layout === "time" ? r.data.layout : "gravity");
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [project]);
  // The work view is read from the core each time it is shown, so it holds the newest runs.
  useEffect(() => {
    if (mode !== "work" || !project) return;
    let live = true;
    setWorkFailure(null);
    commands
      .workGraph(project)
      .then((r) => {
        if (!live) return;
        if (r.status === "ok") setWork(r.data);
        else setWorkFailure(r.error);
      })
      .catch((e: unknown) => live && setWorkFailure(notAnswering("The agent's work could not be loaded", e)));
    return () => {
      live = false;
    };
  }, [mode, project]);
  const keep = (m: Mode, l: Layout) => {
    if (project) void commands.setGraphView(project, { mode: m, layout: l }).catch(() => undefined);
  };
  const setMode = (m: Mode) => {
    setModeNow(m);
    keep(m, layout);
  };
  const setLayout = (l: Layout) => {
    setLayoutNow(l);
    keep(mode, l);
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
        {project ? (
          <button type="button" aria-pressed={mode === "work"} onClick={() => setMode("work")}>
            Work
          </button>
        ) : null}
      </div>
      {mode === "work" ? (
        workFailure ? (
          <FailureNotice failure={workFailure} />
        ) : work ? (
          <GraphView {...props} work={work} />
        ) : (
          <p className="empty">Loading the agent's work…</p>
        )
      ) : mode === "2d" ? (
        <GraphView {...props} />
      ) : (
        <ThreeDFailed instead={<GraphView {...props} />}>
          <Suspense fallback={<p className="empty">Opening the 3D view…</p>}>
            <Graph3D {...props} layout={layout} onLayout={setLayout} />
          </Suspense>
        </ThreeDFailed>
      )}
    </div>
  );
}

/**
 * Where the 3D view cannot be drawn (no WebGL, or the view throws) the window says so in a line and shows the 2D
 * view in its place (S291). Leaving 3D and choosing it again tries afresh.
 */
class ThreeDFailed extends Component<{ children: ReactNode; instead: ReactNode }, { failed: string | null }> {
  state = { failed: null as string | null };

  static getDerivedStateFromError(e: unknown) {
    const why = e instanceof Error ? e.message : String(e);
    // three.js names itself and its class when it finds no WebGL: the line says it in plain words.
    return { failed: /webgl/i.test(why) ? "WebGL is not available" : why.replace(/\.+$/, "") };
  }

  render() {
    if (this.state.failed === null) return this.props.children;
    return (
      <>
        <p role="alert" className="failure">
          {`The 3D view cannot be drawn on this computer (${this.state.failed}). The graph is shown in 2D instead.`}
        </p>
        {this.props.instead}
      </>
    );
  }
}
