import { useEffect, useRef, useState, type ReactNode } from "react";
import type { CitationView } from "../bindings";
import "../stage.css";
import "./build.stage.css";
import { FailureNotice } from "./FailureNotice";
import type { MapRun } from "./MapJob";
import { ProjectGraph } from "./ProjectGraph";

const some = (n: number, one: string, many: string) => (n === 1 ? one : many);

/** The problems with which the core refuses Map again before anything goes (S486). */
const NOT_STARTED = new Set(["app/no-deep-mapper", "app/question-running"]);

/**
 * The build view (S297, ADR 0116): a map seen being built across the whole window. The project's graph grows on
 * its stage, 2D where 3D cannot be drawn, under a glass strip that says the step the map is in, the document
 * being read and the things and links so far, with Stop and "Carry on working", which closes the view while the
 * map goes on in the status bar; Escape is "Carry on working". When the map ends the strip says how in one line,
 * a failure with what to do next, and the view stays with the graph as it stands until it is closed.
 *
 * It draws the map the status bar draws (`run`, lifted from `MapJob`) and the graph the core's feed gives:
 * every word and number is the core's. While it is open what is behind it in the window is inert, and the
 * keyboard cannot be taken there; what is laid over it, an ask of the app among them, shows above it and keeps
 * the keyboard. `wiki` is the room beside the graph for the Wiki as it is written.
 */
export function BuildView({
  project,
  name,
  run,
  mapping,
  onClose,
  onOpenEvidence,
  onOpenNodePage,
  wiki,
  models,
}: {
  project: string;
  /** The project's name, as the view's title. */
  name: string;
  run: MapRun;
  /** A map of this project is running. */
  mapping: boolean;
  /** "Carry on working", Escape, and Close once the map has ended: the view goes, the map does not. */
  onClose: () => void;
  onOpenEvidence: (citation: CitationView) => void;
  onOpenNodePage?: (node: string, label: string) => void;
  /** The Wiki as it is written, beside the graph. */
  wiki?: ReactNode;
  /** For a map that had no model to read with (S422): whether there is one now, Settings at Models, and the map
   * started again. */
  models?: { ready: boolean; setUp: () => void; mapNow: () => void };
}) {
  const root = useRef<HTMLElement>(null);
  const { frame, doing } = run;
  // A map that has ended says so in its last frame; one started again is running, whatever the last one said.
  const end = !mapping && frame !== null && frame.kind !== "started" && frame.kind !== "progress" ? frame : null;
  const [stopping, setStopping] = useState(false);
  useEffect(() => {
    if (end) setStopping(false);
  }, [end]);

  // Escape is "Carry on working", unless something is laid over the view: then the key is that thing's.
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || root.current?.nextElementSibling) return;
      e.preventDefault();
      close.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // Nothing behind the view can be clicked or typed into: what comes before it in the window is inert while it
  // is open, and the keyboard, should it land there, is brought back. What comes after it is laid over it.
  useEffect(() => {
    const view = root.current;
    if (!view) return;
    const behind: Element[] = [];
    for (let el = view.previousElementSibling; el; el = el.previousElementSibling) {
      if (el.hasAttribute("inert")) continue;
      el.setAttribute("inert", "");
      behind.push(el);
    }
    view.focus();
    const onFocus = (e: FocusEvent) => {
      const to = e.target;
      if (!(to instanceof Node) || view.contains(to)) return;
      if (view.compareDocumentPosition(to) & Node.DOCUMENT_POSITION_PRECEDING) view.focus();
    };
    document.addEventListener("focusin", onFocus);
    return () => {
      document.removeEventListener("focusin", onFocus);
      for (const el of behind) el.removeAttribute("inert");
    };
  }, []);

  const waits = end?.kind === "finished" && end.needsModels === true;
  // Map again refused before anything went (S486): nothing failed, and the map is as it was.
  const refused = end?.kind === "failed" && NOT_STARTED.has(end.failure.problem);
  const eyebrow =
    end === null
      ? "Mapping the folder"
      : waits
        ? "Waiting for a model"
        : end.kind === "finished"
          ? "The map is built"
          : end.kind === "stopped"
            ? "The map was stopped"
            : refused
              ? "Map again was not started"
              : "The map failed";
  const others = doing ? doing.reading.length - 1 : 0;

  return (
    <section ref={root} className={wiki ? "build-view stage with-wiki" : "build-view stage"} role="dialog" aria-modal="true" aria-label={`The map of ${name}`} tabIndex={-1}>
      <header className="build-strip stage-glass">
        <div className="build-title">
          <p className="stage-eyebrow">{eyebrow}</p>
          <h2 className="stage-title" title={name}>
            {name}
          </h2>
        </div>
        {end === null ? (
          <div className="build-doing">
            <p className="build-step">
              <span className="stage-strong">{doing?.words ?? "Starting the map"}</span>
              {doing?.counted ? <span className="stage-mono build-count">{`${doing.counted.done} of ${doing.counted.total}`}</span> : null}
            </p>
            {doing?.counted ? (
              <div
                className="build-bar"
                role="progressbar"
                aria-label={doing.words}
                aria-valuemin={0}
                aria-valuemax={doing.counted.total}
                aria-valuenow={doing.counted.done}
              >
                <span style={{ width: `${doing.counted.total > 0 ? (100 * doing.counted.done) / doing.counted.total : 0}%` }} />
              </div>
            ) : (
              <div className="build-bar moving" role="progressbar" aria-label={doing?.words ?? "Starting the map"}>
                <span />
              </div>
            )}
            <p className="build-reading stage-mono" title={doing && doing.reading.length > 0 ? doing.reading.join(", ") : undefined}>
              {doing && doing.reading.length > 0 ? (others > 0 ? `${doing.reading[others]} and ${others} more` : doing.reading[0]) : " "}
            </p>
          </div>
        ) : end.kind === "failed" ? (
          <div className="build-end">
            <FailureNotice failure={end.failure} />
          </div>
        ) : (
          <p className="build-end build-said" role="status">
            {end.kind === "finished" ? end.short || end.words : end.words || `Stopped after ${end.done} of ${end.total} steps.`}
          </p>
        )}
        {/* While it runs, what the graph holds so far; once it has ended, the map's own line says what was built. */}
        {end === null && doing && (doing.things > 0 || doing.links > 0) ? (
          <div className="build-counts" role="group" aria-label="So far">
            <p>
              <span className="stage-mono build-number">{doing.things.toLocaleString("en-GB")}</span>{" "}
              <span className="stage-quiet">{some(doing.things, "thing", "things")}</span>
            </p>
            <p>
              <span className="stage-mono build-number">{doing.links.toLocaleString("en-GB")}</span>{" "}
              <span className="stage-quiet">{some(doing.links, "link", "links")}</span>
            </p>
          </div>
        ) : null}
        <div className="build-buttons">
          {end === null ? (
            <>
              <button
                key="stop"
                type="button"
                className="stage-button"
                disabled={stopping}
                onClick={() => {
                  setStopping(true);
                  run.stop();
                }}
              >
                {stopping ? "Stopping…" : "Stop"}
              </button>
              <button key="carry-on" type="button" className="stage-button build-main" onClick={onClose}>
                Carry on working
              </button>
            </>
          ) : (
            <>
              {waits && models ? (
                <button key="models" type="button" className="stage-button build-main" onClick={models.ready ? models.mapNow : models.setUp}>
                  {models.ready ? "Map it now" : "Set up models…"}
                </button>
              ) : null}
              {/* A button of its own, never Stop reused: a press meant for Stop as the map ends does not close the view. */}
              <button key="close" type="button" className={waits && models ? "stage-button" : "stage-button build-main"} onClick={onClose}>
                Close
              </button>
            </>
          )}
        </div>
      </header>
      <div className="build-graph">
        <ProjectGraph key={project} project={project} mapping={mapping} onOpenEvidence={onOpenEvidence} onOpenNodePage={onOpenNodePage} />
      </div>
      {wiki ? (
        <aside className="build-wiki stage-glass" aria-label="Wiki">
          {wiki}
        </aside>
      ) : null}
    </section>
  );
}
