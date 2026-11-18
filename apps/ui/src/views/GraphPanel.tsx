import { Component, lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import { commands, type Failure, type WorkGraphView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { GraphView, type GraphViewProps } from "./GraphView";
import type { Layout } from "./graphLayouts";

// three.js is large, so the 3D view is a part of its own, loaded as the graph opens.
const Graph3D = lazy(() => import("./Graph3D"));

type Mode = "2d" | "3d" | "work";

/**
 * The project's graph: 3D until another view is chosen (S294, ADR 0115), with a toggle to 2D, every node of which is
 * a control with words, and one to the work view (S061), the agent's own steps drawn over the map in 2D; the core
 * keeps the choice and the 3D view's layout for the project, so it opens as it was left (S060). In 3D the toggle is
 * among the stage's own controls.
 */
export function GraphPanel(props: GraphViewProps) {
  const { project } = props;
  // A project's view is the core's to say: nothing is drawn until it has, so a project left in 2D never opens
  // the 3D view first. With no project there is nothing kept, and the graph opens in 3D.
  const [mode, setModeNow] = useState<Mode | null>(project ? null : "3d");
  const [layout, setLayoutNow] = useState<Layout>("gravity");
  const [work, setWork] = useState<WorkGraphView | null>(null);
  const [workFailure, setWorkFailure] = useState<Failure | null>(null);
  useEffect(() => {
    if (!project) return;
    let live = true;
    commands
      .graphView(project)
      .then((r) => {
        if (!live) return;
        if (r.status !== "ok") return setModeNow("3d");
        setModeNow(r.data.mode === "2d" || r.data.mode === "work" ? r.data.mode : "3d");
        setLayoutNow(r.data.layout === "sphere" || r.data.layout === "time" ? r.data.layout : "gravity");
      })
      .catch(() => live && setModeNow("3d"));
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
    keep(mode ?? "3d", l);
  };
  // With nothing mapped there is no graph to draw; while a map runs the view stands ready, so the first things
  // are seen arriving (S295).
  if (props.slice.nodes.length === 0 && !props.growing) return <GraphView {...props} />;
  if (mode === null) return <p className="empty side-empty">Loading the graph…</p>;
  const toggle = (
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
  );
  return (
    <div className="graph-panel">
      {mode === "3d" ? null : toggle}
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
        <ThreeDFailed toggle={toggle} instead={<GraphView {...props} />}>
          <Suspense fallback={<p className="empty">Opening the 3D view…</p>}>
            <Graph3D {...props} layout={layout} onLayout={setLayout} onMode={setMode} />
          </Suspense>
        </ThreeDFailed>
      )}
    </div>
  );
}

/**
 * Where the 3D view cannot be drawn (no WebGL, or the view throws) the window says so in a line and shows the 2D
 * view in its place (S291), under the toggle the stage would have held. Leaving 3D and choosing it again tries
 * afresh.
 */
class ThreeDFailed extends Component<{ children: ReactNode; toggle: ReactNode; instead: ReactNode }, { failed: string | null }> {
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
        {this.props.toggle}
        <p role="alert" className="failure">
          {`The 3D view cannot be drawn on this computer (${this.state.failed}). The graph is shown in 2D instead.`}
        </p>
        {this.props.instead}
      </>
    );
  }
}
