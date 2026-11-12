import { useEffect, useRef, useState } from "react";
import { commands, type AngleView, type Failure, type ProjectAnglesView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * The composer's perspective picker (S119). The project's perspectives, at most its cap, its default first;
 * choosing one puts its `@handle` into the question, as typing it does, and the core reads the handles from
 * the question's words: an addressed perspective always answers. One whose pack is off in the project is
 * greyed, with the core's words. Below them, the rest of the person's library: taking one in when the
 * project holds its cap asks which one goes.
 */
export type PerspectivesProps = {
  project: string;
  question: string;
  onQuestion: (question: string) => void;
  disabled?: boolean;
  /** The perspectives the picker read, for the composer's @ completion. */
  onHeld?: (held: AngleView[]) => void;
};

/** The question with `handle` put in, at its start, once. */
export function addressing(question: string, handle: string): string {
  const words = question.toLowerCase().split(/\s+/);
  if (words.includes(handle.toLowerCase())) return question;
  return question.trim() === "" ? `${handle} ` : `${handle} ${question.replace(/^\s+/, "")}`;
}

/** The handle being typed at `caret`: an `@` starting a word, and what follows it so far. */
export function typingHandle(text: string, caret: number): { start: number; typed: string } | null {
  const before = text.slice(0, caret);
  const m = /(^|[\s(])@([a-zA-Z0-9-]*)$/.exec(before);
  if (!m) return null;
  return { start: before.length - m[2].length - 1, typed: m[2].toLowerCase() };
}

/** The perspectives `typed` may complete to: those on whose handle starts with it. */
export function completions(held: AngleView[], typed: string): AngleView[] {
  return held.filter((a) => a.off === null && a.handle.slice(1).startsWith(typed));
}

export function Perspectives({ project, question, onQuestion, disabled, onHeld }: PerspectivesProps) {
  const [view, setView] = useState<ProjectAnglesView | null>(null);
  const [open, setOpen] = useState(false);
  const [taking, setTaking] = useState<AngleView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const box = useRef<HTMLDivElement>(null);

  // The list is a pop-up: a click anywhere else puts it away, and so does a question being sent.
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]);
  useEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);

  // The composer's callback, read when a list arrives, so a new one each render reads nothing again.
  const told = useRef(onHeld);
  told.current = onHeld;
  const shown = (v: ProjectAnglesView) => {
    setView(v);
    told.current?.(v.held);
  };

  useEffect(() => {
    let gone = false;
    setView(null);
    setTaking(null);
    commands
      .projectAngles(project)
      .then((r) => {
        if (gone) return;
        if (r.status === "ok") shown(r.data);
        else setFailure(r.error);
      })
      .catch((e: unknown) => !gone && setFailure(notAnswering("The perspectives could not be read", e)));
    return () => {
      gone = true;
    };
  }, [project]);

  const takeIn = (a: AngleView, out: string | null) => {
    setFailure(null);
    commands
      .swapAngle(project, a.id, out)
      .then((r) => {
        if (r.status === "ok") {
          setTaking(null);
          shown(r.data);
        } else if (r.error.problem === "app/angles-full") {
          setTaking(a);
        } else {
          setFailure(r.error);
        }
      })
      .catch((e: unknown) => setFailure(notAnswering("The perspective could not be taken in", e)));
  };

  if (view === null) return failure ? <FailureNotice failure={failure} /> : null;
  return (
    <div className="perspectives" ref={box}>
      <button type="button" aria-expanded={open} disabled={disabled} onClick={() => setOpen(!open)}>
        Perspective
      </button>
      {open ? (
        <div role="group" aria-label="Perspectives">
          <ul aria-label="This project's perspectives">
            {view.held.map((a) => (
              <li key={a.id} className={a.off ? "perspective off" : "perspective"}>
                <button
                  type="button"
                  disabled={a.off !== null || disabled}
                  title={a.off ?? undefined}
                  onClick={() => onQuestion(addressing(question, a.handle))}
                >
                  {a.name} {a.handle}
                </button>
                {a.default ? <span className="perspective-note"> Default perspective</span> : null}
                {a.off ? <span className="perspective-note"> {a.off}</span> : null}
              </li>
            ))}
          </ul>
          {view.library.length > 0 ? (
            <ul aria-label="More perspectives">
              {view.library.map((a) => (
                <li key={a.id}>
                  <button type="button" disabled={disabled} onClick={() => takeIn(a, null)}>
                    Add {a.name}
                  </button>
                </li>
              ))}
            </ul>
          ) : null}
          {taking ? (
            <div role="dialog" aria-label="Which one goes?">
              <p>
                This project holds {view.cap} perspectives. Which one goes for {taking.name}?
              </p>
              {view.held.map((a) => (
                <button key={a.id} type="button" onClick={() => takeIn(taking, a.id)}>
                  Swap out {a.name}
                </button>
              ))}
              <button type="button" onClick={() => setTaking(null)}>
                Cancel
              </button>
            </div>
          ) : null}
        </div>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}
