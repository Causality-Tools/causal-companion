import { useEffect, useState } from "react";
import { commands, type Failure, type UpdatesView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * Settings › About › Updates (S112): the person's choice to check when the app starts, off until they turn it
 * on, "Check now", and, when a newer version is offered, "Download and check". The core reads the feed, checks
 * the download's signature and the version inside it; the window shows where that left things. View state only.
 */
export function Updates() {
  const [view, setView] = useState<UpdatesView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);
  const take = (what: string, call: () => ReturnType<typeof commands.updates>) => {
    setBusy(true);
    call()
      .then((r) => {
        if (r.status === "ok") {
          setView(r.data);
          setFailure(null);
        } else {
          setFailure(r.error);
        }
      })
      .catch((e: unknown) => setFailure(notAnswering(what, e)))
      .finally(() => setBusy(false));
  };
  useEffect(() => take("Updates could not be read", () => commands.updates()), []);
  const state = view?.state;
  return (
    <div className="updates" role="group" aria-label="Updates">
      <h4>Updates</h4>
      {view && !view.setUp ? <p className="muted">Updates aren't set up in this build.</p> : null}
      {view?.setUp ? (
        <>
          <label className="check">
            <input
              type="checkbox"
              checked={view.automatic}
              disabled={busy}
              onChange={(e) => {
                const on = e.target.checked;
                take("The update setting could not be saved", () => commands.setUpdateChecks(on));
              }}
            />
            Check automatically when the app starts
          </label>
          <p className="muted small">Nothing is checked unless this is on or you press Check now; each check is in the outbound log.</p>
          <button type="button" disabled={busy} onClick={() => take("The update check could not be made", () => commands.checkForUpdate())}>
            Check now
          </button>
          {state?.kind === "upToDate" ? <p>This is the newest version.</p> : null}
          {state?.kind === "available" ? (
            <>
              <p>Version {state.version} is available.</p>
              {state.notes ? <p className="muted">{state.notes}</p> : null}
              <button type="button" disabled={busy} onClick={() => take("The update could not be downloaded", () => commands.downloadUpdate())}>
                Download and check
              </button>
            </>
          ) : null}
          {state?.kind === "ready" ? <p role="status">{state.words}</p> : null}
          {state?.kind === "failed" ? <FailureNotice failure={state.failure} /> : null}
          {view.lastChecked ? <p className="muted small">Last checked {view.lastChecked}.</p> : null}
        </>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}
