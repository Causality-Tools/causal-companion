import { useEffect, useRef, useState } from "react";
import { commands, events, type QuestionAsked } from "../bindings";
import { diffLine } from "./StepList";

/** The line a question's difference follows, as the core writes it (S353). */
const WHAT_CHANGES = "What changes:";

/**
 * A question's words. Those of a change to a file carry the change after "What changes:", up to the next empty
 * line (S353): drawn as the lines taken out and put in, without the file's two header lines, which the title
 * already gives.
 */
function Words({ words }: { words: string }) {
  const paragraphs = words.split("\n\n");
  return (
    <div id="question-words">
      {paragraphs.map((p, i) => {
        if (!p.startsWith(`${WHAT_CHANGES}\n`)) return <p key={i}>{p}</p>;
        const lines = p
          .slice(WHAT_CHANGES.length + 1)
          .split("\n")
          .filter((line) => diffLine(line) !== "diff-file");
        return (
          <pre key={i} className="diff" aria-label="What changes">
            {lines.map((line, n) => (
              <span key={n} className={diffLine(line)}>
                {/* Where a change starts is said by its lines; the header's line numbers are not for a person. */}
                {diffLine(line) === "diff-hunk" ? (n === 0 ? "" : "⋯\n") : `${line}\n`}
              </span>
            ))}
          </pre>
        );
      })}
    </div>
  );
}

/**
 * A question the app asks the person (S278), as a takeover: it covers the window, the page behind it blurred,
 * and waits until it is answered. It takes the place of the system's message dialogs: the backup warning,
 * "Save changes?", a deletion, a yes or Cancel, and the confirmation of a call that cannot be taken back. Escape
 * gives the choice that changes nothing; nothing behind the takeover can be clicked or typed into.
 *
 * The questions come from the core by an event; one asked before the window was listening is read when it
 * opens. The window sends back only which question and which of its choices.
 */
export function QuestionTakeover() {
  const [waiting, setWaiting] = useState<QuestionAsked[]>([]);
  const add = (q: QuestionAsked) => setWaiting((all) => (all.some((w) => w.id === q.id) ? all : [...all, q].sort((a, b) => a.id - b.id)));
  useEffect(() => {
    let gone = false;
    const stop = events.questionAsked.listen((e) => !gone && add(e.payload));
    commands
      .questionsWaiting()
      .then((r) => !gone && r.status === "ok" && r.data.forEach(add))
      .catch(() => undefined);
    return () => {
      gone = true;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, []);
  const asked = waiting[0] ?? null;
  const answer = (q: QuestionAsked, choice: string) => {
    setWaiting((all) => all.filter((w) => w.id !== q.id));
    void commands.answerQuestion(q.id, choice).catch(() => undefined);
  };
  // Escape is the choice that changes nothing; the first button to take the keyboard is that one too, so Return
  // never deletes or allows by accident.
  const safe = useRef<HTMLButtonElement | null>(null);
  useEffect(() => {
    if (!asked) return;
    safe.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        answer(asked, asked.cancel);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [asked?.id]);
  if (!asked) return null;
  return (
    <div className="takeover-backdrop">
      <section className="takeover" role="alertdialog" aria-modal="true" aria-labelledby="question-title" aria-describedby="question-words">
        <h2 id="question-title">{asked.title}</h2>
        <Words words={asked.words} />
        <div className="takeover-choices">
          {asked.choices.map((c) => (
            <button
              key={c.key}
              type="button"
              ref={c.key === asked.cancel ? safe : undefined}
              className={c.kind === "primary" ? "primary" : c.kind === "danger" ? "danger" : undefined}
              onClick={() => answer(asked, c.key)}
            >
              {c.words}
            </button>
          ))}
        </div>
        {waiting.length > 1 ? <p className="muted small">{waiting.length - 1} more to answer after this.</p> : null}
      </section>
    </div>
  );
}
