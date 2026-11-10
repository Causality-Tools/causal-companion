import { useState, type FormEvent } from "react";
import { commands, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { Sheet } from "./Sheet";
import { notAnswering } from "./failures";

/**
 * The recovery code, shown once (S107): the code the core just made, for the person to keep. Nothing is typed
 * back. After a recovery it is the new code that replaced the one typed, and closing the sheet starts the app
 * again so it opens the restored data. The sheet is put away only by its own button: it has no Close and Escape
 * does nothing, since this is the one time the code is shown. View state only: the code is held while the sheet
 * is open and no longer.
 */
export function RecoveryCodeSheet({ code, restored, onKept }: { code: string; restored: boolean; onKept: () => void }) {
  return (
    <Sheet title="Your recovery code">
      <div className="recovery-code-sheet">
        {restored ? (
          <p>Your data is restored on this computer. This is your new recovery code: the one you typed no longer works.</p>
        ) : (
          <p>This code gets your data back on a new computer, with a copy of your data folder.</p>
        )}
        <p className="recovery-code" aria-label="Recovery code">
          {code}
        </p>
        <p>
          Write it down and keep it somewhere safe, away from this computer. It is shown only this once, and the app
          never asks for it in everyday use.
        </p>
        <div className="form-buttons sheet-foot">
          <button type="button" className="primary" onClick={onKept}>
            {restored ? "I've kept it: open my data" : "I've kept it"}
          </button>
        </div>
      </div>
    </Sheet>
  );
}

/**
 * The recovery code's entry (S107), offered by the core where this computer cannot unlock the data: the person
 * types the code they kept, and the core restores the data or says the code doesn't match. Where the core says
 * this computer already holds a key, to other data, the entry says before anything is restored that it will be
 * replaced. View state only.
 */
export function RecoveryEntry({ replacesKey, onRestored }: { replacesKey: boolean; onRestored: (newCode: string) => void }) {
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const restore = (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setFailure(null);
    commands
      .recover(typed)
      .then((r) => (r.status === "ok" ? onRestored(r.data) : setFailure(r.error)))
      .catch((err: unknown) => setFailure(notAnswering("Your recovery code could not be checked", err)))
      .finally(() => setBusy(false));
  };
  return (
    <form className="recovery-entry" aria-label="Use your recovery code" onSubmit={restore}>
      <label>
        Recovery code
        <input
          type="text"
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          autoComplete="off"
          autoCapitalize="characters"
          spellCheck={false}
          disabled={busy}
        />
      </label>
      <p className="muted small">The 7 groups of 5 characters you kept when the app first ran, or after you last used it.</p>
      {replacesKey ? (
        <p role="note" className="small">
          This computer already holds a key, and it opens other data, not this data folder. Restoring replaces it: the
          data it opens could then be opened only with that data's own recovery code.
        </p>
      ) : null}
      <div className="form-buttons">
        <button type="submit" className="primary" disabled={busy || typed.trim() === ""}>
          {busy ? "Restoring…" : "Restore my data"}
        </button>
      </div>
      {failure ? <FailureNotice failure={failure} /> : null}
    </form>
  );
}
