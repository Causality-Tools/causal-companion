import { useEffect, useRef, useState } from "react";
import { commands, type ReadinessView } from "../bindings";
import { usePageShown } from "./pageShown";

/** How often what is ready is read again while something is missing: a host being added finishes on its own. */
const AGAIN_EVERY_MS = 5_000;

/** The last answer read, shown at once wherever it is asked for next, until a newer one comes: the core may be
 * busy reading the hosts themselves. */
let last: ReadinessView | null = null;
/** The reads asked for and the newest answered, so an older answer never replaces a newer one. */
let asked = 0;
let answered = 0;

/** Forgets the last answer read, for tests. */
export function forgetReadiness() {
  last = null;
}

/** Whether the app has the models it needs (S422), as the core keeps it, with no host asked: read as the window
 * opens, again whenever `again` changes, and every few seconds while the app cannot work yet and the window is
 * seen; with `whole`, while anything optional is missing too. Null until the first answer. */
export function useReadiness(again: unknown = null, whole = false): ReadinessView | null {
  const [ready, setReady] = useState<ReadinessView | null>(last);
  const here = useRef(true);
  const shown = usePageShown();
  const missing = !ready?.ready || (whole && ready.lines.some((l) => !l.ready));
  useEffect(() => {
    here.current = true;
    return () => void (here.current = false);
  }, []);
  useEffect(() => {
    const read = () => {
      const mine = ++asked;
      commands
        .readiness()
        .then((r) => {
          if (r.status !== "ok" || mine < answered) return;
          answered = mine;
          last = r.data;
          if (here.current) setReady(r.data);
        })
        .catch(() => undefined);
    };
    read();
    const every = missing && shown ? window.setInterval(read, AGAIN_EVERY_MS) : undefined;
    return () => window.clearInterval(every);
  }, [again, shown, missing]);
  return ready;
}

/** One thing the app needs, or one job checked: there or not, and the core's words for it. */
export function ReadyRow({ name, there, optional = false, words, marks }: { name: string; there: boolean; optional?: boolean; words: string; marks: [string, string] }) {
  return (
    <li className={there ? "there" : optional ? "optional" : "missing"}>
      <span className="ready-mark" role="img" aria-label={there ? marks[0] : marks[1]}>
        {there ? "✓" : optional ? "" : "!"}
      </span>
      <span>
        <strong>{name}</strong>
        <span className="muted">{words}</span>
      </span>
    </li>
  );
}

/**
 * Get ready (S422), first on the Start screen while a model the app needs is missing: each thing it needs,
 * there or not, in the core's words, with one button to Settings, Models, where all of it is set up. Once the
 * app can work, only what is optional and missing is offered, in one line. View state only.
 */
export function GetReady({ ready, onSetUp }: { ready: ReadinessView | null; onSetUp: () => void }) {
  if (!ready || ready.lines.every((l) => l.ready)) return null;
  if (ready.ready)
    return (
      <section className="get-ready small" aria-label="Get ready">
        {ready.lines
          .filter((l) => !l.ready)
          .map((l) => (
            <p key={l.name}>
              <strong>{l.name}</strong> <span className="muted">{l.words}</span>
            </p>
          ))}
        <button type="button" onClick={onSetUp}>
          Get it…
        </button>
      </section>
    );
  return (
    <section className="get-ready" aria-label="Get ready">
      <h2>Get ready</h2>
      <p className="muted">Causal Companion works with models on machines you run. Set them up once, for every project.</p>
      <ul className="ready-lines">
        {ready.lines.map((l) => (
          <ReadyRow key={l.name} name={l.name} there={l.ready} optional={l.optional} words={l.words} marks={["Ready", "Missing"]} />
        ))}
      </ul>
      <button type="button" className="primary" onClick={onSetUp}>
        Set up models…
      </button>
    </section>
  );
}
