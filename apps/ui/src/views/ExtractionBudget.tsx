import { useEffect, useState, type FormEvent } from "react";
import { commands, type ExtractionBudgetView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * The extraction budget (S047), in the app's settings under Harness (S287): the tokens a month the app may spend
 * in a project reading new and changed files on its own, in the core's words. One figure, which every project
 * follows. Save hands it to the core, which keeps it for the person; 0 reads nothing on its own.
 */
export function ExtractionBudget() {
  const [view, setView] = useState<ExtractionBudgetView | null>(null);
  const [typed, setTyped] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);

  const show = (v: ExtractionBudgetView) => {
    setView(v);
    setTyped(String(v.tokens));
  };
  useEffect(() => {
    commands
      .extractionBudget(null)
      .then((r) => (r.status === "ok" ? show(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The extraction budget could not be read", e)));
  }, []);

  const whole = /^\d+$/.test(typed.trim());
  const save = (e: FormEvent) => {
    e.preventDefault();
    setFailure(null);
    commands
      .setExtractionBudget(Number(typed.trim()))
      .then((r) => (r.status === "ok" ? show(r.data) : setFailure(r.error)))
      .catch((err: unknown) => setFailure(notAnswering("The budget could not be saved; nothing changed", err)));
  };

  return (
    <form className="settings-section" aria-label="Extraction budget" onSubmit={save}>
      <h3>Extraction budget</h3>
      {view ? <p className="muted small">{view.words}</p> : null}
      <div className="form-buttons">
        <input
          type="number"
          min={0}
          max={4294967295}
          step={1}
          aria-label="Tokens a month"
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
        />
        <span className="muted">tokens a month</span>
        <button type="submit" disabled={!view || !whole || Number(typed.trim()) === view.tokens}>
          Save
        </button>
      </div>
      {failure ? <FailureNotice failure={failure} /> : null}
    </form>
  );
}
