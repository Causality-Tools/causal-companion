import { useEffect, useRef, useState } from "react";
import { commands, type CauseToCheckView, type CitationView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * The causes System One found and is not sure enough to draw (S428): each with why it waits and the words of the
 * document it rests on, which open the document there. The person says whether it is a cause: yes draws it on the
 * graph as theirs, no keeps it out for good, and either is undone in one press. One line above the graph until it
 * is opened, and nothing at all where nothing waits. The core gives the order and every word about a cause.
 */
export function CausesToCheck({
  project,
  mapping,
  onOpenEvidence,
  onAnswered,
}: {
  project: string;
  /** A map is running: the list is read again as it ends. */
  mapping: boolean;
  onOpenEvidence: (c: CitationView) => void;
  /** The map changed: what is drawn is read again. */
  onAnswered: () => void;
}) {
  const [causes, setCauses] = useState<CauseToCheckView[]>([]);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  useEffect(() => {
    if (mapping) return;
    let here = true;
    commands
      .causesToCheck(project)
      .then((r) => {
        if (!here) return;
        if (r.status === "ok") setCauses(r.data);
        else setFailure(r.error);
      })
      .catch((e: unknown) => here && setFailure(notAnswering("The causes to check could not be listed", e)));
    return () => {
      here = false;
    };
  }, [project, mapping]);

  const answer = (c: CauseToCheckView, yes: boolean | null) => {
    setBusy(true);
    setFailure(null);
    commands
      .checkCause(project, c.from, c.to, yes)
      .then((r) => {
        if (!live.current) return;
        if (r.status !== "ok") return setFailure(r.error);
        setCauses((held) => inPlace(held, r.data));
        onAnswered();
      })
      .catch((e: unknown) => live.current && setFailure(notAnswering("Your answer could not be kept; nothing changed", e)))
      .finally(() => live.current && setBusy(false));
  };

  const waiting = causes.filter((c) => c.answer == null).length;
  if (causes.length === 0) return failure ? <FailureNotice failure={failure} /> : null;
  const line = waiting === 0 ? "No causes to check" : waiting === 1 ? "1 cause to check" : `${waiting} causes to check`;
  return (
    <section className="causes-to-check" aria-label="Causes to check">
      <button type="button" className="causes-line" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span>{line}</span>
        <span>{open ? "Hide" : "Show"}</span>
      </button>
      {failure ? <FailureNotice failure={failure} /> : null}
      {open ? (
        <ul>
          {causes.map((c) => (
            <li key={`${c.from}|${c.to}`}>
              <p className="cause-pair">
                {c.cause} <span aria-label="led to">→</span> {c.effect}
              </p>
              <p className="cause-why">{c.why}</p>
              <button type="button" className="cause-quote" title="Open the document here" onClick={() => onOpenEvidence(c.quote)}>
                <q>{c.quote.snippet}</q>
                {c.quote.title ? <span>{c.quote.title}</span> : null}
              </button>
              {c.answer == null ? (
                <div className="form-buttons">
                  <button type="button" disabled={busy} onClick={() => answer(c, true)}>
                    It is a cause
                  </button>
                  <button type="button" disabled={busy} onClick={() => answer(c, false)}>
                    It is not
                  </button>
                </div>
              ) : (
                <div className="form-buttons">
                  <span>{c.answer ? "On the graph, as your answer." : "Kept off the graph."}</span>
                  <button type="button" disabled={busy} onClick={() => answer(c, null)}>
                    Undo
                  </button>
                </div>
              )}
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}

/**
 * The list as it now is, each cause where it stood: an answer never moves the next one from under the pointer.
 * It changes nothing it is given, for React may run it twice.
 */
function inPlace(held: CauseToCheckView[], now: CauseToCheckView[]): CauseToCheckView[] {
  const key = (c: CauseToCheckView) => `${c.from}|${c.to}`;
  const fresh = new Map(now.map((c) => [key(c), c]));
  const stood = new Set(held.map(key));
  return [...held.flatMap((c) => fresh.get(key(c)) ?? []), ...now.filter((c) => !stood.has(key(c)))];
}
