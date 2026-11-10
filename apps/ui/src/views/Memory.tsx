import { useEffect, useState } from "react";
import { commands, type ChangeView, type Failure, type LessonView, type MemoryView } from "../bindings";
import { AboutYou } from "./AboutYou";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * Memory (S100, S102, S103, S104): under About you, the person's profile ({@link AboutYou}); under From your projects, the lessons each project holds and the harness it
 * adopted from a win, with Go back; under Across your projects, the wins shared with every project in
 * closed form, and each one taken back, saying why and the run that showed harm. A lesson learned while a
 * project document, a web page or a tool's output was in view waits first in its project's list, with Keep
 * and Discard: it steers nothing until it is kept.
 *
 * The person's control over what a project remembers (S103): Pin exempts a lesson from the curator and
 * brings an archived one back; Start fresh archives every lesson and sets the adopted harness aside in one
 * change; and each change the project's ledger holds is listed with Undo where it can be undone on its
 * own: the newest first, and the earlier ones when asked for, so none is out of reach. The core gives the
 * order and every word; view state only.
 */
export function Memory() {
  const [memory, setListed] = useState<MemoryView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<string | null>(null);
  // The earlier changes the person asked to see, by project, as the core listed them.
  const [earlier, setEarlier] = useState<Record<string, ChangeView[]>>({});

  // Memory as the core hands it back after a change: the earlier changes shown were listed before it.
  const setMemory = (m: MemoryView) => {
    setEarlier({});
    setListed(m);
  };

  useEffect(() => {
    commands
      .lessons()
      .then((r) => (r.status === "ok" ? setListed(r.data) : setFailure(r.error)))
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

  const pin = (project: string, lesson: LessonView, pinned: boolean) => {
    setBusy(true);
    setSaid(null);
    setFailure(null);
    commands
      .pinLesson(project, lesson.id, pinned)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setMemory(r.data);
        setSaid(pinned ? "Pinned. It is never retired for want of use." : "Unpinned.");
      })
      .catch((e: unknown) => setFailure(notAnswering("The lesson could not be pinned; nothing changed", e)))
      .finally(() => setBusy(false));
  };

  const startFresh = (project: string) => {
    setBusy(true);
    setSaid(null);
    setFailure(null);
    commands
      .startFresh(project)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setMemory(r.data);
        setSaid("Started fresh. This project's next question is planned as if it had learned nothing. Undo it under Changes.");
      })
      .catch((e: unknown) => setFailure(notAnswering("The project could not start fresh; nothing changed", e)))
      .finally(() => setBusy(false));
  };

  const undo = (project: string, change: string) => {
    setBusy(true);
    setSaid(null);
    setFailure(null);
    commands
      .undoChange(project, change)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setMemory(r.data);
        setSaid("Undone. What it changed is as it was before.");
      })
      .catch((e: unknown) => setFailure(notAnswering("The change could not be undone; nothing changed", e)))
      .finally(() => setBusy(false));
  };

  const showEarlier = (project: string) => {
    setBusy(true);
    setSaid(null);
    setFailure(null);
    commands
      .earlierChanges(project)
      .then((r) => (r.status === "ok" ? setEarlier((e) => ({ ...e, [project]: r.data })) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The earlier changes could not be listed", e)))
      .finally(() => setBusy(false));
  };

  return (
    <div className="memory">
      <AboutYou />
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
                <ul className="lesson-list" aria-label="Lessons">
                  {p.lessons.map((l) => (
                    <li key={l.id} className={l.quarantined ? "lesson quarantined" : "lesson"}>
                      <p>
                        When {l.cue}: {l.lesson}
                      </p>
                      <p className="muted small">
                        {l.standing} {l.source} Confidence: {l.confidence}.
                      </p>
                      <div className="form-buttons">
                        {l.quarantined ? (
                          <>
                            <button type="button" disabled={busy} onClick={() => review(p.project, l, true)}>
                              Keep
                            </button>
                            <button type="button" disabled={busy} onClick={() => review(p.project, l, false)}>
                              Discard
                            </button>
                          </>
                        ) : null}
                        <button type="button" disabled={busy} onClick={() => pin(p.project, l, !l.pinned)}>
                          {l.pinned ? "Unpin" : "Pin"}
                        </button>
                      </div>
                    </li>
                  ))}
                </ul>
                {p.archived.length > 0 ? (
                  <>
                    <p className="muted small">Archived. No run reads these, and nothing is deleted.</p>
                    <ul className="lesson-list" aria-label="Archived lessons">
                      {p.archived.map((l) => (
                        <li key={l.id} className="lesson taken-back">
                          <p>
                            When {l.cue}: {l.lesson}
                          </p>
                          <p className="muted small">
                            {l.standing} {l.source} Confidence: {l.confidence}.
                          </p>
                          <div className="form-buttons">
                            <button type="button" disabled={busy} onClick={() => pin(p.project, l, true)}>
                              Pin
                            </button>
                          </div>
                        </li>
                      ))}
                    </ul>
                  </>
                ) : null}
                {p.canStartFresh ? (
                  <div className="start-fresh">
                    <p className="muted small">
                      Start fresh archives every lesson of this project and sets its adopted harness aside, in one
                      change you can undo.
                    </p>
                    <div className="form-buttons">
                      <button type="button" disabled={busy} onClick={() => startFresh(p.project)}>
                        Start fresh
                      </button>
                    </div>
                  </div>
                ) : null}
                {p.changes.length > 0 ? (
                  <>
                    <p className="muted small">Changes, the newest first. Each can be undone on its own while what it changed still stands.</p>
                    <ul className="change-list" aria-label="Changes">
                      {[...p.changes, ...(earlier[p.project] ?? [])].map((c) => (
                        <li key={c.id} className="change">
                          <span>
                            {c.day}: {c.words}
                          </span>
                          {c.canUndo ? (
                            <button type="button" disabled={busy} onClick={() => undo(p.project, c.id)}>
                              Undo
                            </button>
                          ) : null}
                        </li>
                      ))}
                    </ul>
                    {p.earlierChanges > 0 && !earlier[p.project] ? (
                      <div className="earlier-changes">
                        <p className="muted small">
                          {p.earlierChanges === 1 ? "And 1 earlier change." : `And ${p.earlierChanges} earlier changes.`}
                        </p>
                        <button type="button" disabled={busy} onClick={() => showEarlier(p.project)}>
                          Show earlier changes
                        </button>
                      </div>
                    ) : null}
                  </>
                ) : null}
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
