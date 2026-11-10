import { useEffect, useState } from "react";
import { commands, type Failure, type LessonView, type MemoryView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * Memory (S100, S102): under From your projects, the lessons each project holds and the harness it adopted
 * from a win, with Go back; under Across your projects, the wins shared with every project in closed form,
 * and each one taken back, saying why and the run that showed harm. A lesson learned while a project
 * document, a web page or a tool's output was in view waits first in its project's list, with Keep and
 * Discard: it steers nothing until it is kept. The core gives the order and every word; view state only.
 */
export function Memory() {
  const [memory, setMemory] = useState<MemoryView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<string | null>(null);

  useEffect(() => {
    commands
      .lessons()
      .then((r) => (r.status === "ok" ? setMemory(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The lessons could not be listed", e)));
  }, []);

  const review = (project: string, lesson: LessonView, keep: boolean) => {
    setBusy(true);
    setSaid(null);
    setFailure(null);
    commands
      .reviewLesson(project, lesson.id, keep)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setMemory(r.data);
        setSaid(keep ? "Kept. It is out of quarantine." : "Discarded. No run reads it, and it is not written again.");
      })
      .catch((e: unknown) => setFailure(notAnswering("The lesson could not be reviewed; nothing changed", e)))
      .finally(() => setBusy(false));
  };

  const goBack = (project: string) => {
    setBusy(true);
    setSaid(null);
    setFailure(null);
    commands
      .goBack(project)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setMemory(r.data);
        setSaid("Gone back. This project's next question runs on the harness before.");
      })
      .catch((e: unknown) => setFailure(notAnswering("The project's harness could not go back; nothing changed", e)))
      .finally(() => setBusy(false));
  };

  return (
    <div className="memory">
      <section className="settings-section" aria-label="From your projects">
        <h3>From your projects</h3>
        {memory ? <p className="muted small">{memory.note}</p> : null}
        {memory && memory.projects.length === 0 ? <p>No lessons yet, and no project has adopted a harness.</p> : null}
        {memory?.projects.map((p) => (
          <section key={p.project} className="memory-project" aria-label={p.name}>
            <h4>{p.name}</h4>
            {p.unavailable ? (
              <p className="muted">Its lessons can't be read just now. {p.unavailable}</p>
            ) : (
              <>
                {p.adopted ? (
                  <div className="adopted-harness">
                    <p>{p.adopted.words}</p>
                    <p className="muted small">{p.adopted.back}</p>
                    <div className="form-buttons">
                      <button type="button" disabled={busy} onClick={() => goBack(p.project)}>
                        Go back
                      </button>
                    </div>
                  </div>
                ) : null}
                {p.lessons.length > 0 ? <p className="muted small">{p.usage}</p> : null}
                <ul className="lesson-list">
                  {p.lessons.map((l) => (
                    <li key={l.id} className={l.quarantined ? "lesson quarantined" : "lesson"}>
                      <p>
                        When {l.cue}: {l.lesson}
                      </p>
                      <p className="muted small">
                        {l.standing} {l.source} Confidence: {l.confidence}.
                      </p>
                      {l.quarantined ? (
                        <div className="form-buttons">
                          <button type="button" disabled={busy} onClick={() => review(p.project, l, true)}>
                            Keep
                          </button>
                          <button type="button" disabled={busy} onClick={() => review(p.project, l, false)}>
                            Discard
                          </button>
                        </div>
                      ) : null}
                    </li>
                  ))}
                </ul>
              </>
            )}
          </section>
        ))}
        {said ? <p role="status">{said}</p> : null}
        {failure ? <FailureNotice failure={failure} /> : null}
      </section>
      {memory && memory.shared.length > 0 ? (
        <section className="settings-section" aria-label="Across your projects">
          <h3>Across your projects</h3>
          <ul className="lesson-list">
            {memory.shared.map((w) => (
              <li key={w.id} className={w.state === "promoted" ? "lesson" : "lesson taken-back"}>
                <p>{w.words}</p>
                {w.why ? <p className="muted small">{w.why}</p> : null}
              </li>
            ))}
          </ul>
        </section>
      ) : null}
    </div>
  );
}
