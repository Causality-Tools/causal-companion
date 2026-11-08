import { useEffect, useState } from "react";
import { commands, type AppInfo, type Checked, type CitationView, type Failure, type ProjectSummary } from "./bindings";
import { CheckNotice } from "./views/CheckNotice";
import { CountJob } from "./views/CountJob";
import { FailureNotice } from "./views/FailureNotice";
import { Hosts } from "./views/Hosts";
import { MapJob } from "./views/MapJob";
import { NewProject } from "./views/NewProject";
import { ProjectChat } from "./views/ProjectChat";
import { ProjectCodex } from "./views/ProjectCodex";
import { ProjectDocument } from "./views/ProjectDocument";
import { ProjectGraph } from "./views/ProjectGraph";
import { ProjectModules } from "./views/ProjectModules";
import { ProjectSettings } from "./views/ProjectSettings";
import { SideTabs, type SideTab } from "./views/SideTabs";
import { ProjectRail } from "./views/ProjectRail";
import { Thread } from "./views/Thread";

// The window draws what the core hands it and holds view state only (ADR 0044).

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
  // The project just made, whose folder starts mapping at once.
  const [fresh, setFresh] = useState<string | null>(null);
  // Counts finished maps, so the project's graph and Codex load afresh after each.
  const [maps, setMaps] = useState(0);
  // The project whose map is running, if any: the core does one thing at a time, so a module switch waits.
  const [mapping, setMapping] = useState<string | null>(null);
  // The question last asked in each project this session, since a reopened answer does not carry it.
  const [questions, setQuestions] = useState<Record<string, string>>({});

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
        <ProjectRail
          projects={projects}
          selectedId={selected}
          onSelect={(id) => {
            setSelected(id);
            setCited(null);
          }}
        />
        {making ? (
          <NewProject
            projects={projects}
            onCreated={(p) => {
              setMaking(false);
              setFresh(p.id);
              setSelected(p.id);
              setCited(null);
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
              startNow={current.id === fresh}
              onRunning={(running) => {
                const id = current.id;
                setMapping((m) => (running ? id : m === id ? null : m));
              }}
              onFinished={() => {
                setFresh(null);
                setMaps((n) => n + 1);
                loadProjects();
              }}
            />
            <ProjectModules key={current.id} project={current.id} mapping={mapping !== null} />
          </header>
        ) : null}
        {current ? (
          <ProjectChat
            key={current.id}
            project={current.id}
            name={current.name}
            lastQuestion={questions[current.id] ?? null}
            onAsked={(q) => setQuestions((qs) => ({ ...qs, [current.id]: q }))}
            onOpenCitation={setCited}
          />
        ) : (
          <Thread turns={[]} onOpenCitation={ignore} onAskAgainInFull={ignore} onApprove={ignore} onDeny={ignore} />
        )}
        {failure ? (
          <p role="alert" className="failure">
            The app could not describe itself: {failure}
          </p>
        ) : null}
      </main>
      <aside className="side" aria-label="Side panel">
        {cited && current ? <ProjectDocument project={current.id} citation={cited} onClose={() => setCited(null)} /> : null}
        {/* Kept while a document is open, so closing it comes back to the same view and selection. */}
        <div className="side-views" hidden={cited !== null && current !== null}>
          <SideTabs tab={tab} onTab={setTab} />
          {tab === "graph" && current ? (
            <ProjectGraph key={`${current.id} ${maps}`} project={current.id} onOpenEvidence={setCited} />
          ) : null}
          {(tab === "graph" || tab === "codex" || tab === "project") && !current ? (
            <p className="empty side-empty">Choose a project to see its graph, Codex and settings.</p>
          ) : null}
          {tab === "project" && current ? (
            <ProjectSettings
              key={current.id}
              project={current}
              projects={projects}
              onSaved={(p) => setProjects((all) => all.map((x) => (x.id === p.id ? p : x)))}
            />
          ) : null}
          {tab === "codex" && current ? <ProjectCodex key={`${current.id} ${maps}`} project={current.id} /> : null}
          {tab === "jobs" ? <CountJob /> : null}
          {tab === "hosts" ? <Hosts seen={cited === null || current === null} /> : null}
        </div>
      </aside>
    </div>
  );
}
