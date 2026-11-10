import { useEffect, useState, type FormEvent } from "react";
import { commands, type ExtractionBudgetView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * A project's extraction budget (S047): the tokens a month the app may spend reading new and changed files on
 * its own, with this month so far in the core's words. Save hands the figure to the core, which keeps it with
 * the project; 0 reads nothing on its own.
 */
export function ExtractionBudget({ project, onSaved }: { project: string; onSaved?: () => void }) {
  const [view, setView] = useState<ExtractionBudgetView | null>(null);
  const [typed, setTyped] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);

  const show = (v: ExtractionBudgetView) => {
    setView(v);
    setTyped(String(v.tokens));
  };
  useEffect(() => {
    commands
      .extractionBudget(project)
      .then((r) => (r.status === "ok" ? show(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The extraction budget could not be read", e)));
  }, [project]);

  const whole = /^\d+$/.test(typed.trim());
  const save = (e: FormEvent) => {
    e.preventDefault();
    setFailure(null);
    commands
      .setExtractionBudget(project, Number(typed.trim()))
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        show(r.data);
        onSaved?.();
      })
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
