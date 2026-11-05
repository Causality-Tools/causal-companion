import { useEffect, useState } from "react";
import { commands, type AppInfo, type Checked, type CitationView, type CodexTree, type Failure, type GraphSlice, type ProjectSummary } from "./bindings";
import { CheckNotice } from "./views/CheckNotice";
import { CodexView } from "./views/CodexView";
import { CountJob } from "./views/CountJob";
import { DocumentView } from "./views/DocumentView";
import { FailureNotice } from "./views/FailureNotice";
import { GraphPanel } from "./views/GraphPanel";
import { MapJob } from "./views/MapJob";
import { NewProject } from "./views/NewProject";
import { SideTabs, type SideTab } from "./views/SideTabs";
import { ProjectRail } from "./views/ProjectRail";
import { Thread } from "./views/Thread";

// The window draws what the core hands it and holds view state only (ADR 0044).
const NO_GRAPH: GraphSlice = { nodes: [], edges: [] };
const NO_CODEX: CodexTree = { folders: [] };

// Projects and turns arrive with the Phase 2 commands; until then the rail and the thread are empty.
export function App() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [dark, setDark] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [cited, setCited] = useState<CitationView | null>(null);
  const [tab, setTab] = useState<SideTab>("graph");
  const [check, setCheck] = useState<{ status: "ok"; data: Checked } | { status: "error"; error: Failure } | null>(null);
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [projectsFailure, setProjectsFailure] = useState<Failure | null>(null);
  const [making, setMaking] = useState(false);

  const loadProjects = () => {
    commands
      .listProjects()
      .then((r) => {
        setProjectsFailure(r.status === "ok" ? null : r.error);
        if (r.status === "ok") setProjects(r.data);
      })
      .catch((e: unknown) =>
        setProjectsFailure({
          problem: "window/projects-not-listed",
          message: `The projects could not be listed: ${String(e)}`,
          nextStep: "Restart the app; if it keeps happening, report it.",
        }),
      );
  };

  useEffect(() => {
    loadProjects();
    commands
      .appInfo()
      .then(setInfo)
      .catch((e: unknown) => setFailure(String(e)));
    commands
      .checkDataFolder()
      .then(setCheck)
      .catch((e: unknown) =>
        setCheck({
          status: "error",
          error: {
            problem: "window/check-not-run",
            message: `The data folder could not be checked: ${String(e)}`,
            nextStep: "Restart the app; if it keeps happening, report it.",
          },
        }),
      );
  }, []);

  const ignore = () => undefined;
  const current = projects.find((p) => p.id === selected) ?? null;
  return (
    <div className="window" data-theme={dark ? "dark" : "light"}>
      <nav className="rail" aria-label="Projects and chats">
        <h1 className="brand">Causal Companion</h1>
        {projectsFailure ? <FailureNotice failure={projectsFailure} /> : null}
        <ProjectRail projects={projects} selectedId={selected} onSelect={setSelected} />
        {making ? (
          <NewProject
            onCreated={(p) => {
              setMaking(false);
              setSelected(p.id);
              loadProjects();
            }}
            onCancel={() => setMaking(false)}
          />
        ) : (
          <button type="button" className="new-project-open" onClick={() => setMaking(true)}>
            New project
          </button>
        )}
        <footer className="rail-foot">
          <button type="button" className="theme-toggle" aria-pressed={dark} onClick={() => setDark(!dark)}>
            Dark theme
          </button>
          <span>{info ? `Version ${info.version}` : null}</span>
        </footer>
      </nav>
      <main className="thread" aria-label="Chat">
        {check?.status === "ok" ? <CheckNotice checked={check.data} /> : null}
        {check?.status === "error" ? <FailureNotice failure={check.error} /> : null}
        {current ? (
          <header className="project-head" aria-label="Project">
            <h2>{current.name}</h2>
            {current.folder ? <p className="muted">{current.folder}</p> : null}
            <MapJob
              key={current.id}
              project={current.id}
              onFinished={loadProjects}
            />
          </header>
        ) : null}
        <Thread turns={[]} onOpenCitation={(_, c) => setCited(c)} onAskAgainInFull={ignore} onApprove={ignore} onDeny={ignore} />
        {failure ? (
          <p role="alert" className="failure">
            The app could not describe itself: {failure}
          </p>
        ) : null}
      </main>
      <aside className="side" aria-label="Side panel">
        {cited ? (
          // The text arrives with Phase 2's document command; until then the view says it is on its way.
          <DocumentView title={cited.doc} text={null} start={cited.start} end={cited.end} onClose={() => setCited(null)} />
        ) : (
          <>
            <SideTabs tab={tab} onTab={setTab} />
            {tab === "graph" ? (
              <GraphPanel slice={NO_GRAPH} onSelectNode={ignore} onSelectEdge={ignore} onOpenEvidence={setCited} />
            ) : null}
            {tab === "codex" ? <CodexView tree={NO_CODEX} page={null} onOpenPage={ignore} onBack={ignore} /> : null}
            {tab === "jobs" ? <CountJob /> : null}
          </>
        )}
      </aside>
    </div>
  );
}
