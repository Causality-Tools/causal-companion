import { useEffect, useRef, useState } from "react";
import { Channel, commands, type JobFrame, type MapFrame } from "../bindings";
import { notAnswering } from "./failures";
import { JobProgress } from "./JobProgress";
import { type MapDoing, type MapWikiFrame, MapStatus } from "./MapStatus";

/**
 * A project's map as its two channels tell it, lifted so the status bar and the build view draw the same map
 * (S297): the job's newest frame, which says how it started or how it ended; what it is doing now; and Stop.
 */
export type MapRun = {
  /** The job's newest frame, none before a map has started. */
  frame: JobFrame | null;
  /** What the map is doing now: the newest frame of its own channel, none until it says. */
  doing: MapDoing | null;
  /** Asks the core to stop the map. */
  stop: () => void;
};

/**
 * Maps the selected project's folder and draws its frames; Stop asks the core to cancel. View state only.
 * `startNow` starts the mapping as the view appears, for a project just made: a folder starts mapping at
 * once, so nobody asks a project with nothing read. Any other project is handed to the core as it is opened,
 * which maps it on its own within its budget if it was mapped before (S047) and otherwise sends nothing.
 * `mapNow` counts the person's Map them now: each one starts their own map.
 * While a map runs the status bar says what it is doing, from the map's own channel (S296): its step, the
 * document being read, the things and links so far. The job's frames still say when it starts and how it ends.
 * The same channel carries the Wiki's plan and each page as it is written (S298): those are handed on as they
 * come and never stand in place of the step.
 * What both channels say is handed up as one `MapRun` (S297), so the build view shows the map the status bar
 * shows; while a map runs the status bar offers Watch, which opens that view.
 * When no map runs it offers four ways to map (arc F3): Update map, which reads what changed, and Map again,
 * which asks first and takes away what the map made (S486, S487), each Fast or Deep as the toggle beside them
 * says for the project (S485).
 */
export function MapJob({
  project,
  onFinished,
  onRunning,
  onProgress,
  onDoing,
  onWiki,
  onRun,
  onWatch,
  onSetUpModels,
  startNow = false,
  mapNow = 0,
  mapped = false,
}: {
  project: string;
  /** The project has been mapped before: Update map and Map again are offered, whatever this window last saw. */
  mapped?: boolean;
  onFinished: () => void;
  /** Told when a map starts and when it ends, however it ends. */
  onRunning?: (running: boolean) => void;
  /** Told at each step of its progress, so what it builds can be shown as it grows (S046). */
  onProgress?: () => void;
  /** Told what the map is doing, each frame in place of the last, and null as a map starts (S296). */
  onDoing?: (doing: MapDoing | null) => void;
  /** Told the Wiki's plan and each of its pages as the map gets to it, and null as a map starts (S298). */
  onWiki?: (frame: MapWikiFrame | null) => void;
  /** Told the map as it stands, each time its frame, its step or its job changes (S297). */
  onRun?: (run: MapRun) => void;
  /** Opens Settings at Models, offered where a map had no model to read with (S422). */
  onSetUpModels?: () => void;
  /** Opens the build view on a running map: given, the status bar offers Watch while one runs (S297). */
  onWatch?: () => void;
  startNow?: boolean;
  /** Counts Map them now from Sources; a new count starts the person's map. */
  mapNow?: number;
}) {
  const [frame, setFrame] = useState<JobFrame | null>(null);
  const [words, setWords] = useState<string | null>(null);
  const [job, setJob] = useState<number | null>(null);
  // What the map is doing now: the newest frame of its own channel, none until it says.
  const [doing, setDoing] = useState<MapDoing | null>(null);
  // How the project is mapped, Fast or Deep (S485): unknown until the core says.
  const [deep, setDeep] = useState<boolean | null>(null);
  // Map again asks first, in place of the buttons (S487): it takes away what the map made.
  const [asking, setAsking] = useState(false);
  // Once only, even when React runs the effect twice in development.
  const started = useRef(false);
  useEffect(() => {
    commands
      .mapDeep(project)
      .then((r) => (r.status === "ok" ? setDeep(r.data) : undefined))
      .catch(() => undefined);
  }, [project]);
  // The person's choice, kept for the project: the next map and question follow it.
  const choose = (d: boolean) => {
    commands
      .setMapDeep(project, d)
      .then((r) => (r.status === "ok" ? setDeep(r.data) : undefined))
      .catch(() => undefined);
  };

  const listen = () => {
    const channel = new Channel<JobFrame>();
    channel.onmessage = (f) => {
      if (f.kind === "started") {
        setWords(f.words);
        setJob(f.job);
      }
      setFrame(f);
      onRunning?.(f.kind === "started" || f.kind === "progress");
      if (f.kind === "progress") onProgress?.();
      if (f.kind === "finished") onFinished();
    };
    return channel;
  };
  // The map's own channel: a map just started has said nothing yet, whatever the one before it said.
  const listenDoing = () => {
    const channel = new Channel<MapFrame>();
    setDoing(null);
    onDoing?.(null);
    onWiki?.(null);
    channel.onmessage = (f) => {
      if (f.kind !== "doing") return onWiki?.(f);
      setDoing(f);
      onDoing?.(f);
    };
    return channel;
  };
  // Update map reads what changed; Map again (S486) first takes away what the map made.
  const start = (fresh = false) => {
    const told = listenDoing();
    const channel = listen();
    onRunning?.(true);
    (fresh ? commands.mapAgain(project, channel, told) : commands.mapProject(project, channel, told))
      .then(setJob)
      .catch((e: unknown) => {
        onRunning?.(false);
        setFrame({ kind: "failed", failure: notAnswering("The folder could not be mapped", e) });
      });
  };
  // The app's own map as the project is opened: nothing is shown until the core sends a frame.
  const startOwn = () => {
    const told = listenDoing();
    commands
      .mapNewFiles(project, listen(), told)
      .then(setJob)
      .catch(() => undefined);
  };
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    if (startNow) start();
    else startOwn();
    // Only as the view appears: a project's view is keyed by its id.
  }, []);
  // Map them now: only a count that changed while this project is open, never the one it opened with.
  const mappedNow = useRef(mapNow);
  useEffect(() => {
    if (mapNow === mappedNow.current) return;
    mappedNow.current = mapNow;
    start();
  }, [mapNow]);
  const cancel = () => {
    if (job !== null) void commands.cancelJob(job);
  };
  // The map as it stands, handed up for the build view: the newest of each channel, and a Stop for this job.
  const tellRun = useRef(onRun);
  tellRun.current = onRun;
  useEffect(() => {
    tellRun.current?.({ frame, doing, stop: cancel });
  }, [frame, doing, job]);

  const running = frame !== null && (frame.kind === "started" || frame.kind === "progress");
  if (running && doing) return <MapStatus doing={doing} onCancel={cancel} onWatch={onWatch} />;
  const been = mapped || frame !== null;
  // Fast or Deep, beside the map's button (S485): what the next map and question do.
  const mode = (
    <span className="map-mode" role="group" aria-label="How the folder is mapped">
      <button type="button" aria-pressed={deep === false} onClick={() => choose(false)} title="Fast: a card for each document, read in depth as questions need it">
        Fast
      </button>
      <button type="button" aria-pressed={deep === true} onClick={() => choose(true)} title="Deep: every document read in depth as it is mapped, which takes far longer">
        Deep
      </button>
    </span>
  );
  // Update map and Map again, beside Fast or Deep (S487): four ways to map, two buttons and the toggle.
  const actions = asking ? (
    <span className="map-again-ask" role="group" aria-label="Map again from scratch?">
      Map again from scratch? What the map made goes first: its graph and Wiki pages. Your own pages, answers and saved replies stay.{" "}
      <button
        type="button"
        className="job-lead"
        onClick={() => {
          setAsking(false);
          start(true);
        }}
      >
        Yes, map again
      </button>{" "}
      <button type="button" onClick={() => setAsking(false)}>
        Cancel
      </button>
    </span>
  ) : (
    <>
      <button type="button" className="job-lead" onClick={() => start()} title="Read what changed in the folder and keep the rest">
        {been ? "Update map" : "Map this folder"}
      </button>
      {been ? (
        <button type="button" className="job-lead-again" onClick={() => setAsking(true)} title="Take away what the map made, then map the folder from scratch">
          Map again…
        </button>
      ) : null}
      {mode}
    </>
  );
  return (
    <>
      <JobProgress words={words} frame={frame} onStart={() => start()} onCancel={cancel} onWatch={onWatch} actions={actions} lead />
      {frame?.kind === "finished" && frame.needsModels && onSetUpModels ? (
        <button type="button" className="job-models" onClick={onSetUpModels}>
          Set up models…
        </button>
      ) : null}
    </>
  );
}
