import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import {
  commands,
  events,
  type AppInfo,
  type ChatHitView,
  type Checked,
  type CitationView,
  type Failure,
  type FileView,
  type LayoutView,
  type ProjectSummary,
  type RecoveryView,
  type StartSkillView,
  type WorkingDocumentView,
} from "./bindings";
import { FailureNotice } from "./views/FailureNotice";
import { BuildView } from "./views/BuildView";
import { EmbedJob } from "./views/EmbedJob";
import { MapJob, type MapRun } from "./views/MapJob";
import { Checklist } from "./views/Checklist";
import { NewProjectSheet } from "./views/NewProjectSheet";
import { NoDocument } from "./views/NoDocument";
import { Outline } from "./views/Outline";
import { PaneBoundary } from "./views/PaneBoundary";
import { ProjectChat } from "./views/ProjectChat";
import { ModuleSuggestion } from "./views/ModuleSuggestion";
import { ChatSearch } from "./views/ChatSearch";
import { ProjectCodex, type CodexOpen } from "./views/ProjectCodex";
import { WikiBuildPanel } from "./views/WikiBuildPanel";
import { wikiTelling } from "./views/wikiBuild";
import { sourcePage } from "./views/citations";
import { ProjectDocument } from "./views/ProjectDocument";
import { ProjectGraph } from "./views/ProjectGraph";
import { Memory } from "./views/Memory";
import { ProjectSettingsSheet } from "./views/ProjectSettingsSheet";
import { SettingsPage } from "./views/SettingsPage";
import type { SettingsGroup } from "./views/SettingsWindow";
import { QuestionTakeover } from "./views/Question";
import { RecoveryCodeSheet, RecoveryEntry } from "./views/Recovery";
import { FoldedEdge, Resizer } from "./views/Resizer";
import { PAGE_LEAST, foldsProject, needsRoom, showsProject } from "./views/pageRoom";
import { Sheet } from "./views/Sheet";
import { Sources } from "./views/Sources";
import { GetReady, useReadiness } from "./views/GetReady";
import { StartScreen } from "./views/StartScreen";
import { TaskPausedNotice } from "./views/ScheduledTasks";
import { StatusBar } from "./views/StatusBar";
import { Toolbar, type DocState } from "./views/Toolbar";
import { WorkingFiles } from "./views/WorkingFiles";
import type { WorkingEditorHandle, WorkingEditorState } from "./views/WorkingEditor";
import type { InsertInto } from "./views/Answer";

// The window draws what the core hands it and holds view state only (ADR 0044).

// The Word editor and its 5 MB of script load only when a project with a Working Document opens.
const WorkingEditor = lazy(() => import("./views/WorkingEditor"));

/** The panes as they open the first time, before the core has said how the person left them. */
const FIRST_LAYOUT: LayoutView = { projectOpen: true, companionOpen: true, projectWidth: 268, companionWidth: 372 };

/** What the centre shows besides the Working Document: the map's graph or Wiki, until closed. */
type CentreView = "document" | "graph" | "codex";

/** What is open over the Companion pane: a citation's passage, or a file chosen in the project pane, read only. */
type Over = { citation: CitationView; file: boolean } | null;

/**
 * The document-first window (S164, ADR 0084): the Working Document in the centre, the project pane on the left,
 * the Companion pane on the right, a toolbar above and a status bar below; with no project open, the start
 * screen. Settings, the open project's among them, is a page that takes over the window (S277).
 */
export function App() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [dark, setDark] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [over, setOver] = useState<Over>(null);
  // A step opened from the graph's work view (S061), handed to the chat, which opens its turn's step list there.
  const [openStep, setOpenStep] = useState<{ project: string; run: string; step: number; n: number } | null>(null);
  const showStep = (project: string, run: string, step: number) => {
    setOver(null);
    setLayout((l) => ({ ...l, companionOpen: true }));
    setOpenStep((o) => ({ project, run, step, n: (o?.n ?? 0) + 1 }));
  };
  const [centre, setCentre] = useState<CentreView>("document");
  // A Wiki page opened from a citation's source, a step or a graph node (S062): the centre shows the Wiki at it.
  const [codexAt, setCodexAt] = useState<CodexOpen | null>(null);
  const openInCodex = (at: { path: string } | { node: string; label: string }) => {
    setCentre("codex");
    setCodexAt((o) => ({ ...at, n: (o?.n ?? 0) + 1 }));
  };
  // Said in the document view when a citation's source page is in the Wiki of a project this one draws on.
  const [sourceElsewhere, setSourceElsewhere] = useState<string | null>(null);
  const [check, setCheck] = useState<{ status: "ok"; data: Checked } | { status: "error"; error: Failure } | null>(null);
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [projectsFailure, setProjectsFailure] = useState<Failure | null>(null);
  const [making, setMaking] = useState(false);
  // Counts answered turns, so what a turn changed in the project pane (its checklist) is read again (S226).
  const [answered, setAnswered] = useState(0);
  // The skills a piece of work can start from (S220, S224), and the one a new project was just made to start.
  const [starts, setStarts] = useState<StartSkillView[]>([]);
  const [starting, setStarting] = useState<{ project: string; skill: StartSkillView } | null>(null);
  const [startFailure, setStartFailure] = useState<Failure | null>(null);
  useEffect(() => {
    void Promise.resolve(commands.startSkills?.())
      .then((r) => r?.status === "ok" && setStarts(r.data))
      .catch(() => undefined);
  }, []);
  // "Start something" (S224): the folder chosen in the system's dialog becomes a new project named for it,
  // which opens with the skill started. Cancelling makes nothing; a folder that cannot be used says why.
  const startSomething = async (skill: StartSkillView) => {
    setStartFailure(null);
    const picked = await commands.pickFolder();
    if (picked.status !== "ok") return setStartFailure(picked.error);
    if (!picked.data) return;
    const made = await commands.newProject(picked.data.name, picked.data.path, false, []);
    if (made.status !== "ok") return setStartFailure(made.error);
    // An Edit works on one document, so its skill also asks which, through the Working Document's own choice.
    if (skill.kind.key === "edit") {
      const chosen = await commands.chooseWorkingDocument(made.data.id);
      if (chosen.status !== "ok") setStartFailure(chosen.error);
    }
    setStarting({ project: made.data.id, skill });
    // Kept by the core until a question is asked, so the project opens with it started again (S253).
    void Promise.resolve(commands.startProjectWith?.(made.data.id, skill.name)).catch(() => undefined);
    setFresh(made.data.id);
    setWatching(made.data.id);
    setSelected(made.data.id);
    setOver(null);
    setCentre("document");
    loadProjects();
  };
  const [memoryOpen, setMemoryOpen] = useState(false);
  // The project just made, whose folders start mapping at once.
  const [fresh, setFresh] = useState<string | null>(null);
  // Counts finished maps, so the project's files load afresh after each and its Wiki reads its tree again; its
  // graph and its Wiki grow in place (S295, S299).
  const [maps, setMaps] = useState(0);
  // What the open project's map tells of the Wiki it is writing (S299), kept here so the build view and the
  // Wiki view both draw it, whichever is opened and whenever.
  const [wikiTold] = useState(wikiTelling);
  // Counts folders added, so the suggestion card asks whether packs fit the files that arrived (S118).
  const [arrivals, setArrivals] = useState(0);
  // Counts Map them now from Sources (S047): each starts the person's own map of the open project.
  const [mapNow, setMapNow] = useState(0);
  // The project whose map is running, if any: the core does one thing at a time, so a module switch waits.
  const [mapping, setMapping] = useState<string | null>(null);
  // The open project's map as the status bar tells it, and the project whose build view is over the window
  // (S297): a project just made opens it for its first map, and Watch in the status bar for any later one.
  const [run, setRun] = useState<(MapRun & { project: string }) | null>(null);
  const [watching, setWatching] = useState<string | null>(null);
  // Leaving a project closes its build view: coming back to it later, a map is in the status bar as ever.
  useEffect(() => setWatching((w) => (w === selected ? w : null)), [selected]);
  // The question last asked in each project this session, since a reopened answer does not carry it.
  const [questions, setQuestions] = useState<Record<string, string>>({});
  const [layout, setLayout] = useState<LayoutView>(FIRST_LAYOUT);
  // The project's Working Document as the core names it; undefined while it is being read. It is held with the
  // project it belongs to (S304), so the window never draws one project's document under another: switching
  // projects, the editor would otherwise ask the new project for a document it does not have.
  const [held, setHeld] = useState<{ project: string | null; doc: WorkingDocumentView | null | undefined }>({ project: null, doc: undefined });
  const working = held.project === selected ? held.doc : undefined;
  const selectedNow = useRef(selected);
  selectedNow.current = selected;
  const setWorking = useCallback((doc: WorkingDocumentView | null | undefined) => setHeld({ project: selectedNow.current, doc }), []);
  const [cannotOpen, setCannotOpen] = useState<Failure | null>(null);
  const [doc, setDoc] = useState<WorkingEditorState | null>(null);
  const [openFailure, setOpenFailure] = useState<Failure | null>(null);
  // What the core says about the in-app models this session, such as that they are off (S017).
  const [modelsNotice, setModelsNotice] = useState<string | null>(null);
  // What the core says to do about the recovery code as the window opens (S107): a code to show once, or the
  // offer to type one; and the new code a recovery gave, shown once before the app starts again.
  const [recovery, setRecovery] = useState<RecoveryView | null>(null);
  const [recoveryFailure, setRecoveryFailure] = useState<Failure | null>(null);
  const [restored, setRestored] = useState<string | null>(null);
  const editor = useRef<WorkingEditorHandle>(null);
  // The turn a search hit opens its project's chat at (S115), counted so the same hit opens it again.
  const [at, setAt] = useState<{ project: string; turn: number; seq: number } | null>(null);

  const loadProjects = useCallback(() => {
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
  }, []);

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
    // The recovery code (S107): the core hands over a new one once, or says to offer its entry. A later answer
    // never takes away a code not yet put away: a development build asks twice, and only the first is handed it.
    commands
      .recovery()
      .then((r) => (r.status === "ok" ? setRecovery((was) => (was?.code ? was : r.data)) : setRecoveryFailure(r.error)))
      .catch(() => undefined);
    commands
      .windowLayout()
      .then((r) => r.status === "ok" && setLayout(r.data))
      .catch(() => undefined);
    // The theme is kept by the core and chosen in Settings, which is a window of its own (S167).
    commands
      .theme()
      .then((r) => r.status === "ok" && setDark(r.data))
      .catch(() => undefined);
    let gone = false;
    const stop = events.themeChanged.listen((e) => !gone && setDark(e.payload.dark));
    return () => {
      gone = true;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [loadProjects]);

  // The in-app models' notice, asked of the core now and every ten seconds while the window is open (S017).
  useEffect(() => {
    let live = true;
    const ask = () =>
      void commands
        .inAppModelsNotice()
        .then((r) => live && r.status === "ok" && setModelsNotice(r.data))
        .catch(() => undefined);
    ask();
    const every = window.setInterval(ask, 10_000);
    return () => {
      live = false;
      window.clearInterval(every);
    };
  }, []);

  // Settings is a page that takes over the window (S277), opened by the cog and on ⌘, as in every Mac app.
  const [settingsOpen, setSettingsOpen] = useState(false);
  // The group Settings opens at, where a button about the models opened it (S422); none for the cog.
  const [settingsAt, setSettingsAt] = useState<SettingsGroup | undefined>(undefined);
  const setUpModels = useCallback(() => {
    setSettingsAt("models");
    setSettingsOpen(true);
  }, []);
  const ready = useReadiness(settingsOpen);
  // Leaving Settings reads the projects again: the organisation's folder chosen there may have made one (S288).
  const closeSettings = useCallback(() => {
    setSettingsOpen(false);
    setSettingsAt(undefined);
    loadProjects();
  }, [loadProjects]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey && e.key === ",") {
        e.preventDefault();
        setSettingsOpen((open) => !open);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // The selected project's Working Document, read again whenever the project changes.
  useEffect(() => {
    setWorking(undefined);
    setCannotOpen(null);
    setDoc(null);
    if (selected === null) return;
    let live = true;
    commands
      .workingDocument(selected)
      .then((r) => live && setHeld({ project: selected, doc: r.status === "ok" ? r.data : null }))
      .catch(() => live && setHeld({ project: selected, doc: null }));
    return () => {
      live = false;
    };
  }, [selected]);

  // The page kept readable (S252): when its margins leave it under its least width with the project pane
  // open, the pane folds, once; opened again by the person it stays, until there is room again.
  const projectByChoice = useRef(false);
  const layoutNow = useRef(layout);
  layoutNow.current = layout;
  const onPageWidth = (px: number) => {
    const l = layoutNow.current;
    if (px >= PAGE_LEAST) projectByChoice.current = false;
    else if (foldsProject(px, l.projectOpen, projectByChoice.current)) keep({ ...l, projectOpen: false });
  };

  // The project pane folds itself when the page needs its room (S270): a margin shows beside the page, or the
  // window is narrow. Nothing of that fold is kept, so the pane comes back when the room does; opened by the
  // person it stays open until they fold it.
  const [margins, setMargins] = useState(false);
  const [windowWidth, setWindowWidth] = useState(() => window.innerWidth);
  const [projectByPerson, setProjectByPerson] = useState(false);
  useEffect(() => {
    const on = () => setWindowWidth(window.innerWidth);
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  }, []);

  const keep = (next: LayoutView) => {
    setLayout(next);
    void commands
      .setWindowLayout(next)
      .then((r) => r.status === "ok" && setLayout(r.data))
      .catch(() => undefined);
  };

  /** Leaves the open project, asking first about unsaved edits: Save, Don't save or Cancel (S163). */
  const leaveTo = async (next: string | null): Promise<boolean> => {
    if (doc?.unsaved) {
      const r = await commands.askUnsaved(doc.name);
      const answer = r.status === "ok" ? r.data : "cancel";
      if (answer === "cancel") return false;
      if (answer === "save" && !(await editor.current?.save())) return false;
    }
    setSelected(next);
    setOver(null);
    setCentre("document");
    setCodexAt(null);
    return true;
  };

  const current = projects.find((p) => p.id === selected) ?? null;
  // A project made to start a skill, and not yet asked anything, opens with it started (S253): the core
  // keeps which, so closing and opening the project, or the app, loses neither the skill nor its kind.
  const opened = current?.id;
  useEffect(() => {
    if (!opened) return;
    let live = true;
    void Promise.resolve(commands.startedWith?.(opened))
      .then((r) => {
        if (live && r?.status === "ok" && r.data) setStarting({ project: opened, skill: r.data });
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [opened]);
  /** Opens a search hit (S115): its project, asking first about unsaved edits, then its chat at the turn. */
  const openHit = (hit: ChatHitView) => {
    const turn = hit.turn ?? null;
    const show = () => {
      setAt(turn === null ? null : { project: hit.project, turn, seq: (at?.seq ?? 0) + 1 });
      setOver(null);
      if (!layout.companionOpen) keep({ ...layout, companionOpen: true });
    };
    if (hit.project === selected) return show();
    void leaveTo(hit.project).then((left) => left && show());
  };
  useEffect(() => {
    setOpenFailure(null);
    setSourceElsewhere(null);
  }, [over]);
  const onEditorState = useCallback((s: WorkingEditorState) => setDoc(s), []);
  const onCannotOpen = useCallback((f: Failure) => setCannotOpen(f), []);

  const newProject = making ? (
    <Sheet title="New project" onClose={() => setMaking(false)}>
      <NewProjectSheet
        projects={projects}
        ready={ready}
        onCreated={(p) => {
          setMaking(false);
          setFresh(p.id);
          setWatching(p.id);
          setSelected(p.id);
          setOver(null);
          setCentre("document");
          loadProjects();
        }}
        onCancel={() => setMaking(false)}
      />
    </Sheet>
  ) : null;

  // The data folder's check shows only when it fails (S164).
  const checkFailed = check?.status === "error" ? <FailureNotice failure={check.error} /> : null;
  const described = failure ? (
    <p role="alert" className="failure">
      The app could not describe itself: {failure}
    </p>
  ) : null;

  // The recovery code, shown once (S107): the one just made, or after a recovery the one that replaced it.
  const shownCode = restored ?? recovery?.code ?? null;
  const recoverySheet = shownCode ? (
    <RecoveryCodeSheet
      code={shownCode}
      restored={restored !== null}
      onKept={() => {
        if (restored !== null) void commands.restartApp().catch(() => undefined);
        setRestored(null);
        setRecovery(null);
      }}
    />
  ) : null;
  const recoveryFailed = recoveryFailure ? <FailureNotice failure={recoveryFailure} /> : null;

  if (!current) {
    return (
      <div className="window" data-theme={dark ? "dark" : "light"}>
        {checkFailed}
        {recoveryFailed}
        {described}
        <TaskPausedNotice onReview={(id) => void leaveTo(id)} />
        <StartScreen
          version={info?.version}
          projects={projects}
          failure={projectsFailure ?? startFailure}
          starts={starts}
          onStart={(s) => void startSomething(s)}
          recovery={recovery?.entry && restored === null ? <RecoveryEntry replacesKey={recovery.replacesKey} onRestored={setRestored} /> : null}
          onOpen={(id) => void leaveTo(id)}
          onNew={() => setMaking(true)}
          onSettings={() => setSettingsOpen(true)}
          ready={<GetReady ready={ready} onSetUp={setUpModels} />}
        />
        {newProject}
        {recoverySheet}
        <QuestionTakeover />
        {settingsOpen ? <SettingsPage onClose={closeSettings} at={settingsAt} /> : null}
      </div>
    );
  }

  const docState: DocState = working ? { name: doc?.name ?? working.name, unsaved: doc?.unsaved ?? false } : null;
  const showEditor = working && centre === "document" && !cannotOpen;
  // The build view draws the project's graph itself, so the one behind it is not drawn twice.
  const watched = watching === current.id;
  const projectShown = showsProject(layout.projectOpen, needsRoom(margins && !!showEditor, windowWidth), projectByPerson);
  // An answer put into the Working Document at the cursor, or over the section under it (S166): the core plans
  // it, the editor puts it in with each claim anchored, and the Companion pane says what happened.
  const insert: InsertInto | undefined = showEditor
    ? {
        section: doc?.section ?? null,
        put: async (answer, mode) => {
          const ed = editor.current;
          if (!ed) return "Open the Working Document first.";
          if (!ed.placed()) return "Click in the document first.";
          if (!answer.run) return "This answer can't be put in: ask the question again.";
          const r = await commands.planAnswerInsert(current.id, answer.run, ed.bookmarkNames());
          if (r.status !== "ok") return `${r.error.message} ${r.error.nextStep}`;
          const sources = Object.fromEntries(
            r.data.anchors.map((a) => [
              a.name,
              answer.claims.find((c) => c.text.trim().replace(/\s*\n\s*/g, " ") === a.text)?.citations ?? [],
            ]),
          );
          const out = ed.insertAnswer(r.data, mode, sources);
          if (!out.ok) return out.words;
          const where = mode === "cursor" ? "at the cursor" : `in place of ${doc?.section ?? "the section"}`;
          const claims = out.anchored === 1 ? "1 claim" : `${out.anchored} claims`;
          const left = r.data.leftOut.length > 0 ? ` Left out: ${r.data.leftOut.join("; ")}.` : "";
          return `Put in ${where}: ${claims}, each anchored to its sources. Save to keep it.${left}`;
        },
      }
    : undefined;
  return (
    <div className="window" data-theme={dark ? "dark" : "light"}>
      <Toolbar
        project={current}
        projects={projects}
        doc={docState}
        projectOpen={projectShown}
        companionOpen={layout.companionOpen}
        onSwitch={(id) => void leaveTo(id)}
        onNew={() => setMaking(true)}
        onProjectSettings={() => setSettingsOpen(true)}
        onMemory={() => setMemoryOpen(true)}
        onCloseProject={() => void leaveTo(null)}
        onToggleProject={() => {
          // Opened by the person, the pane stays open however narrow the page: the choice is theirs (S252).
          projectByChoice.current = !projectShown;
          setProjectByPerson(!projectShown);
          keep({ ...layout, projectOpen: !projectShown });
        }}
        onToggleCompanion={() => keep({ ...layout, companionOpen: !layout.companionOpen })}
        onOpenInWord={() => void commands.openWorkingInWord(current.id)}
      />
      <TaskPausedNotice onReview={(id) => void leaveTo(id)} />
      {checkFailed}
      {recoveryFailed}
      {described}
      <div className="panes">
        {projectShown ? (
          <aside className="project-pane" aria-label="Project" style={{ width: layout.projectWidth }}>
            <PaneBoundary name="project pane">
              <Sources
                key={current.id}
                project={current}
                projects={projects}
                acceptDrops={!making && !settingsOpen && !memoryOpen}
                refresh={maps}
                onMapNow={mapping === null ? () => setMapNow((n) => n + 1) : undefined}
                onFoldersAdded={() => setArrivals((n) => n + 1)}
              />
              {working !== undefined ? (
                <WorkingFiles
                  project={current.id}
                  // Listed again after a map and after each answered turn: a run may have made or changed a
                  // file, and kept a backup of it (S352).
                  refresh={maps + answered}
                  working={working?.path ?? null}
                  onOpen={(f: FileView) => {
                    // A page of the Wiki opens in the Wiki (S438); any other file over the Companion pane, which is
                    // unfolded for it.
                    if (f.page) return openInCodex({ path: f.page });
                    if (!f.doc) return setOver(null);
                    setOver({ citation: { doc: f.doc, start: 0, end: 0, snippet: "", title: f.name }, file: true });
                    if (!layout.companionOpen) keep({ ...layout, companionOpen: true });
                  }}
                />
              ) : null}
              <ChatSearch project={current.id} onOpen={openHit} />
              <Checklist project={current.id} refresh={answered} />
              {showEditor ? <Outline items={doc?.outline ?? []} onChoose={(id) => editor.current?.scrollTo(id)} /> : null}
              {/* The pane's last section (S226): what the project knows, the Wiki and the map, each opening at the centre. */}
              <section className="pane-section" aria-label="What it knows">
                <h3 className="pane-heading">What it knows</h3>
                <div className="form-buttons">
                  <button type="button" aria-pressed={centre === "graph"} onClick={() => setCentre(centre === "graph" ? "document" : "graph")}>
                    Graph
                  </button>
                  <button
                    type="button"
                    aria-pressed={centre === "codex"}
                    onClick={() => {
                      setCodexAt(null);
                      setCentre(centre === "codex" ? "document" : "codex");
                    }}
                  >
                    Wiki
                  </button>
                </div>
              </section>
            </PaneBoundary>
            <Resizer
              label="Resize the project pane"
              width={layout.projectWidth}
              side="left"
              onResize={(w) => setLayout((l) => ({ ...l, projectWidth: w }))}
              onDone={(w) => keep({ ...layout, projectWidth: w })}
              onFold={(kept) => {
                setProjectByPerson(false);
                keep({ ...layoutNow.current, projectWidth: kept ?? layoutNow.current.projectWidth, projectOpen: false });
              }}
            />
          </aside>
        ) : (
          <FoldedEdge
            label="Unfold the project pane"
            side="left"
            onUnfold={() => {
              // Unfolded by the person, it stays open however narrow the page (S252).
              projectByChoice.current = true;
              setProjectByPerson(true);
              keep({ ...layoutNow.current, projectOpen: true });
            }}
          />
        )}
        <main className="centre" aria-label="Document">
          <PaneBoundary name="document">
            {centre === "graph" ? (
              <div className="centre-view">
                <button type="button" className="centre-close" onClick={() => setCentre("document")}>
                  Close the graph
                </button>
                {watched ? null : (
                  <ProjectGraph
                    key={current.id}
                    project={current.id}
                    mapping={mapping === current.id}
                    onOpenEvidence={(c) => setOver({ citation: c, file: false })}
                    onOpenStep={(run, step) => showStep(current.id, run, step)}
                    onOpenNodePage={(node, label) => openInCodex({ node, label })}
                  />
                )}
              </div>
            ) : centre === "codex" ? (
              <div className="centre-view">
                <button type="button" className="centre-close" onClick={() => setCentre("document")}>
                  Close the Wiki
                </button>
                <ProjectCodex
                  key={current.id}
                  project={current.id}
                  openAt={codexAt}
                  telling={wikiTold}
                  mapping={mapping === current.id}
                  refresh={maps}
                />
              </div>
            ) : working === undefined ? (
              <p className="empty centre-empty">Opening the project…</p>
            ) : showEditor ? (
              <Suspense fallback={<p className="empty centre-empty">Opening the editor…</p>}>
                <WorkingEditor
                  key={current.id}
                  ref={editor}
                  project={current.id}
                  dark={dark}
                  onState={onEditorState}
                  onCannotOpen={onCannotOpen}
                  onOpenCitation={(c) => setOver({ citation: c, file: false })}
                  onPageWidth={onPageWidth}
                  onMargins={setMargins}
                />
              </Suspense>
            ) : (
              <div className="centre-view">
                <NoDocument
                  project={current.id}
                  problem={cannotOpen}
                  onChosen={(d) => {
                    if (d) {
                      setWorking(d);
                      setCannotOpen(null);
                      loadProjects();
                    }
                  }}
                />
                {cannotOpen || watched ? null : (
                  <ProjectGraph
                    key={current.id}
                    project={current.id}
                    mapping={mapping === current.id}
                    onOpenEvidence={(c) => setOver({ citation: c, file: false })}
                    onOpenStep={(run, step) => showStep(current.id, run, step)}
                    onOpenNodePage={(node, label) => openInCodex({ node, label })}
                  />
                )}
              </div>
            )}
          </PaneBoundary>
        </main>
        {layout.companionOpen ? (
          <aside className="companion-pane" aria-label="Companion" style={{ width: layout.companionWidth }}>
            <Resizer
              label="Resize the Companion pane"
              width={layout.companionWidth}
              side="right"
              onResize={(w) => setLayout((l) => ({ ...l, companionWidth: w }))}
              onDone={(w) => keep({ ...layout, companionWidth: w })}
              onFold={(kept) => keep({ ...layoutNow.current, companionWidth: kept ?? layoutNow.current.companionWidth, companionOpen: false })}
            />
            <PaneBoundary name="Companion pane">
              {over ? (
                <div className="over">
                  <div className="over-actions">
                    <button type="button" className="back" onClick={() => setOver(null)}>
                      ← Back to the chat
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        void commands
                          .openDocumentFile(current.id, over.citation.doc)
                          .then((r) => setOpenFailure(r.status === "ok" ? null : r.error))
                          .catch(() => undefined)
                      }
                    >
                      Open the file
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        const at = sourcePage(over.citation);
                        if ("path" in at) return openInCodex(at);
                        const from = projects.find((p) => p.id === at.project)?.name ?? "a project this one draws on";
                        setSourceElsewhere(`This document is of ${from}: its source page is in that project's Wiki.`);
                      }}
                    >
                      Its Wiki page
                    </button>
                  </div>
                  {openFailure ? <FailureNotice failure={openFailure} /> : null}
                  {sourceElsewhere ? (
                    <p role="status" className="muted">
                      {sourceElsewhere}
                    </p>
                  ) : null}
                  <ProjectDocument
                    project={current.id}
                    citation={over.citation}
                    onClose={() => setOver(null)}
                    onOpenCitation={(c) => setOver({ citation: c, file: false })}
                  />
                </div>
              ) : null}
              <div className="companion-chat" hidden={over !== null}>
                <ModuleSuggestion key={`packs-${current.id}`} project={current.id} refresh={maps + arrivals} />
                <ProjectChat
                  key={current.id}
                  project={current.id}
                  name={current.name}
                  startWith={starting?.project === current.id ? starting.skill : undefined}
                  onAnswered={() => setAnswered((n) => n + 1)}
                  onDraftDocument={async (run, docType) => {
                    const r = await commands.draftWorkingDocument(current.id, run, docType);
                    if (r.status !== "ok") return `${r.error.message} ${r.error.nextStep}`.trim();
                    setWorking(r.data);
                    setCannotOpen(null);
                    setCentre("document");
                    loadProjects();
                    return `Written as ${r.data.name} in the Working Folder and opened. Not source-checked.`;
                  }}
                  lastQuestion={questions[current.id] ?? null}
                  onAsked={(q) => {
                    setQuestions((qs) => ({ ...qs, [current.id]: q }));
                    // Asked with or without it, the project no longer opens with a skill started (S253).
                    setStarting((s) => (s?.project === current.id ? null : s));
                  }}
                  onOpenCitation={(c) => setOver({ citation: c, file: false })}
                  insert={insert}
                  document={
                    showEditor && doc
                      ? {
                          name: doc.name,
                          selection: doc.selection ?? "",
                          selectionChanged: doc.selectionChanged ?? false,
                          read: () => editor.current?.openFile() ?? null,
                          apply: async (written, how, why) => {
                            if (!editor.current) return "Open the Working Document first.";
                            // The Companion's first change to the document keeps a copy of it as saved (S191).
                            const kept = await commands.backUpWorkingDocument(current.id);
                            if (kept.status !== "ok") return `${kept.error.message} Nothing was changed.`;
                            const out = editor.current.propose(written, how, why);
                            if (!out.ok || !kept.data) return out.words;
                            return `${out.words} A copy of the document as it was saved is kept first: Backups/${kept.data}.`;
                          },
                        }
                      : undefined
                  }
                  at={at?.project === current.id ? at : null}
                  openStep={openStep?.project === current.id ? openStep : null}
                  onOpenCodexPage={(path) => openInCodex({ path })}
                />
              </div>
            </PaneBoundary>
          </aside>
        ) : (
          <FoldedEdge label="Unfold the Companion pane" side="right" onUnfold={() => keep({ ...layoutNow.current, companionOpen: true })} />
        )}
      </div>
      <StatusBar
        onSettings={() => setSettingsOpen(true)}
        level={current.private ? "Private" : "Shared"}
        notice={[modelsNotice, showEditor ? doc?.notice : null].filter(Boolean).join(" ") || null}
        jobs={
          <>
            <MapJob
              key={current.id}
              project={current.id}
              startNow={current.id === fresh}
              mapNow={mapNow}
              mapped={current.mapped}
              onSetUpModels={setUpModels}
              onRunning={(running) => {
                const id = current.id;
                setMapping((m) => (running ? id : m === id ? null : m));
              }}
              onFinished={() => {
                setFresh(null);
                setMaps((n) => n + 1);
                loadProjects();
              }}
              onRun={(r) => setRun({ ...r, project: current.id })}
              onWiki={(f) => wikiTold.tell(current.id, f)}
              onWatch={() => setWatching(current.id)}
            />
            <EmbedJob key={`embed-${current.id}`} project={current.id} />
          </>
        }
      />
      {/* The build view (S297): over the window, under Settings, a sheet and an ask, which come after it. */}
      {watched && run?.project === current.id ? (
        <BuildView
          project={current.id}
          name={current.name}
          run={run}
          mapping={mapping === current.id}
          onClose={() => setWatching(null)}
          models={{
            ready: ready !== null && ready.ready && !(current.private && ready.private),
            setUp: setUpModels,
            mapNow: () => setMapNow((n) => n + 1),
          }}
          onOpenEvidence={(c) => {
            // Evidence opens in the Companion pane, so the view makes way for it; the map goes on.
            setOver({ citation: c, file: false });
            setLayout((l) => ({ ...l, companionOpen: true }));
            setWatching(null);
          }}
          onOpenNodePage={(node, label) => {
            openInCodex({ node, label });
            setWatching(null);
          }}
          wiki={<WikiBuildPanel key={current.id} project={current.id} telling={wikiTold} mapping={mapping === current.id} refresh={maps} />}
        />
      ) : null}
      {newProject}
      {recoverySheet}
      <QuestionTakeover />
      {settingsOpen ? (
        <SettingsPage
          onClose={closeSettings}
          at={settingsAt}
          project={{
            name: current.name,
            settings: (
              <ProjectSettingsSheet
                key={current.id}
                project={current}
                projects={projects}
                onSaved={(p) => setProjects((all) => all.map((x) => (x.id === p.id ? p : x)))}
                onDocument={(d) => {
                  setWorking(d);
                  setCannotOpen(null);
                  loadProjects();
                }}
                onDeleted={() => {
                  setSettingsOpen(false);
                  setSelected(null);
                  loadProjects();
                }}
              />
            ),
          }}
        />
      ) : null}
      {memoryOpen ? (
        <Sheet title="Memory" onClose={() => setMemoryOpen(false)}>
          <Memory />
        </Sheet>
      ) : null}
    </div>
  );
}
