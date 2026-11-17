import { useEffect, useState } from "react";
import { commands, type Failure, type OrganisationView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * The organisation's folder (S288), in the app's settings: the one folder every project draws on, chosen once
 * in the system's dialog, with its state in the core's words. Change… chooses another; Remove stops every
 * project drawing on it and keeps its project. View state only: the core makes or finds its project.
 */
export function Organisation() {
  const [view, setView] = useState<OrganisationView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    commands
      .organisation()
      .then((r) => (r.status === "ok" ? setView(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The organisation's folder could not be read", e)));
  }, []);

  const set = (choose: boolean) => {
    setBusy(true);
    setFailure(null);
    commands
      .setOrganisation(choose)
      .then((r) => (r.status === "ok" ? setView(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The organisation's folder could not be changed; nothing changed", e)))
      .finally(() => setBusy(false));
  };

  return (
    <section className="settings-section organisation" aria-label="Your organisation">
      <h3>Your organisation</h3>
      {view ? (
        <>
          <p>
            {view.name ? <strong>{view.name}</strong> : null} <span className="muted">{view.words}</span>
          </p>
          <div className="form-buttons">
            <button type="button" disabled={busy} onClick={() => set(true)}>
              {view.name ? "Change…" : "Choose a folder…"}
            </button>
            {view.name ? (
              <button type="button" disabled={busy} onClick={() => set(false)}>
                Remove
              </button>
            ) : null}
          </div>
        </>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
