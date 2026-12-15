import { useState } from "react";
import { commands, type CheckedModelsView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { ReadyRow, useReadiness } from "./GetReady";
import { notAnswering } from "./failures";

/**
 * What the app works with, first in Settings, Models: each thing it needs, there or not, from what it keeps
 * (S422), and Check models, which asks each model on its host for real and says what answered, for Shared and
 * for Private projects (S424). It is read again whenever `changed` does, and while anything
 * is missing. View state only.
 */
export function ModelsReady({ changed, canCheck }: { changed: string; canCheck: boolean }) {
  const ready = useReadiness(changed, true);
  // What a check found, until the hosts change.
  const [checked, setChecked] = useState<{ at: string; found: CheckedModelsView } | null>(null);
  const [checking, setChecking] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const found = checked?.at === changed ? checked?.found : null;
  const check = () => {
    setChecking(true);
    setChecked(null);
    setFailure(null);
    commands
      .checkModels()
      .then((r) => (r.status === "ok" ? setChecked({ at: changed, found: r.data }) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The models could not be checked", e)))
      .finally(() => setChecking(false));
  };
  if (!ready && !canCheck) return null;
  return (
    <div className="models-ready" role="group" aria-label="What the app works with">
      {found ? (
        <ul className="ready-lines" aria-label="What the check found">
          {[...found.lines, found.private].map((l) => (
            <ReadyRow key={`${l.name} ${l.words}`} name={l.name} there={l.passed} words={l.words} marks={["Answered", "Failed"]} />
          ))}
        </ul>
      ) : ready ? (
        <ul className="ready-lines" aria-label="What the app has">
          {ready.lines.map((l) => (
            <ReadyRow key={l.name} name={l.name} there={l.ready} optional={l.optional} words={l.words} marks={["Ready", "Missing"]} />
          ))}
          {ready.private ? <ReadyRow name="Private projects" there={false} words={ready.private} marks={["Ready", "Missing"]} /> : null}
        </ul>
      ) : null}
      {canCheck ? (
        <div className="form-buttons">
          <button type="button" disabled={checking} onClick={check}>
            {checking ? "Asking each model…" : "Check models"}
          </button>
          <span className="muted small" role="status">
            {checking
              ? "A model that has to load first can take a minute."
              : found
                ? found.lines.every((l) => l.passed)
                  ? "Every model the app needs answered."
                  : "Something needs putting right."
                : "Asks each one a question, and says what answered."}
          </span>
        </div>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}
