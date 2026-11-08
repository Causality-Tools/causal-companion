import { useEffect, useState, type FormEvent } from "react";
import { commands, type CacheSettingsView, type Failure, type ProjectCacheView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * Settings › Model hosts › Saved model replies (S153): how long each reply is kept, how many there are and their
 * size, and clearing them all, which asks first.
 */
export function SavedReplies() {
  const [view, setView] = useState<CacheSettingsView | null>(null);
  const [days, setDays] = useState("");
  const [asking, setAsking] = useState(false);
  const [said, setSaid] = useState<string | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);

  const shown = (v: CacheSettingsView) => {
    setView(v);
    setDays(String(v.lifeDays));
  };

  useEffect(() => {
    commands
      .cacheSettings()
      .then((r) => (r.status === "ok" ? shown(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The saved model replies could not be read", e)));
  }, []);

  const keep = (e: FormEvent) => {
    e.preventDefault();
    setFailure(null);
    commands
      .setCacheLife(Number(days))
      .then((r) => (r.status === "ok" ? shown(r.data) : setFailure(r.error)))
      .catch((err: unknown) => setFailure(notAnswering("The change could not be saved", err)));
  };

  const clear = () => {
    setAsking(false);
    commands
      .clearCache(null)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setSaid(r.data);
        return commands.cacheSettings().then((s) => (s.status === "ok" ? shown(s.data) : setFailure(s.error)));
      })
      .catch((err: unknown) => setFailure(notAnswering("The saved replies could not be cleared", err)));
  };

  return (
    <section className="saved-replies" aria-label="Saved model replies">
      <h3>Saved model replies</h3>
      <p className="muted">Each model call's reply is kept, so the same call is never made twice, by any of your projects.</p>
      {view ? <p>{view.words}</p> : null}
      <form className="cache-life" aria-label="How long each reply is kept" onSubmit={keep}>
        <label>
          Keep each reply for
          <input type="number" min={1} max={365} value={days} onChange={(e) => setDays(e.target.value)} />
          days
        </label>
        <button type="submit">Keep</button>
      </form>
      {asking ? (
        <div className="sharing-change" role="alertdialog" aria-label="Clear every saved reply">
          <p>Clear every saved reply? Each call will be asked of its host again, which takes the time it took the first time.</p>
          <div className="form-buttons">
            <button type="button" onClick={clear}>
              Clear all
            </button>
            <button type="button" onClick={() => setAsking(false)}>
              Cancel
            </button>
          </div>
        </div>
      ) : (
        <button type="button" disabled={!view || view.replies === 0} onClick={() => setAsking(true)}>
          Clear all…
        </button>
      )}
      {said ? <p role="status">{said}</p> : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}

/** A project's saved replies, in its settings: how many, where they are kept, and clearing them, which asks first. */
export function ProjectSavedReplies({ project, name }: { project: string; name: string }) {
  const [view, setView] = useState<ProjectCacheView | null>(null);
  const [asking, setAsking] = useState(false);
  const [said, setSaid] = useState<string | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);

  const load = () =>
    commands
      .projectCache(project)
      .then((r) => (r.status === "ok" ? setView(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The saved replies could not be read", e)));

  useEffect(() => {
    void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [project]);

  const clear = () => {
    setAsking(false);
    commands
      .clearCache(project)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setSaid(r.data);
        return load();
      })
      .catch((err: unknown) => setFailure(notAnswering("The saved replies could not be cleared", err)));
  };

  return (
    <section className="saved-replies" aria-label="Saved replies">
      <h3>Saved replies</h3>
      {view ? <p>{view.words}</p> : null}
      {asking ? (
        <div className="sharing-change" role="alertdialog" aria-label={`Clear the saved replies of ${name}`}>
          <p>Clear the saved replies of {name}? Its calls will be asked of their hosts again.</p>
          <div className="form-buttons">
            <button type="button" onClick={clear}>
              Clear them
            </button>
            <button type="button" onClick={() => setAsking(false)}>
              Cancel
            </button>
          </div>
        </div>
      ) : (
        <button type="button" disabled={!view || view.replies === 0} onClick={() => setAsking(true)}>
          Clear…
        </button>
      )}
      {said ? <p role="status">{said}</p> : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
