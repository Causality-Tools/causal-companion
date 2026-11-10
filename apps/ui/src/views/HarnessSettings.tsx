import { useEffect, useState, type FormEvent } from "react";
import { commands, type Failure, type HarnessSettingView, type HarnessSettingsView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * The harness's settings (S105): every gate on what the harness learns and shares, each with its default and the
 * value in force. Without a project they are the person's own, in Settings › Harness; with one they are that
 * project's, which may only tighten: the core offers only values at least as tight as the person's, refuses a
 * loosening in words, and "Follow my settings" clears the project's own value. The core keeps every value and
 * records each change in its ledger; a change steers the next question. View state only.
 */
export function HarnessSettings({ project }: { project?: string }) {
  const [view, setView] = useState<HarnessSettingsView | null>(null);
  // The numbers being typed, by setting, until Set sends one.
  const [typed, setTyped] = useState<Record<string, string>>({});
  const [failure, setFailure] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);
  const scope = project ?? null;

  const shown = (v: HarnessSettingsView) => {
    setView(v);
    setTyped({});
  };

  useEffect(() => {
    commands
      .harnessSettings(scope)
      .then((r) => (r.status === "ok" ? shown(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The harness's settings could not be read", e)));
  }, [scope]);

  const set = (key: string, value: string | null) => {
    setBusy(true);
    setFailure(null);
    commands
      .setHarnessSetting(scope, key, value)
      .then((r) => (r.status === "ok" ? shown(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The setting could not be changed; nothing changed", e)))
      .finally(() => setBusy(false));
  };

  const control = (s: HarnessSettingView) => {
    if (s.choices.length > 0)
      return (
        <select aria-label={s.label} value={s.value} disabled={busy} onChange={(e) => set(s.key, e.target.value)}>
          {s.choices.map((c) => (
            <option key={c.value} value={c.value}>
              {c.words}
            </option>
          ))}
        </select>
      );
    const now = typed[s.key] ?? s.value;
    const send = (e: FormEvent) => {
      e.preventDefault();
      set(s.key, now);
    };
    return (
      <form className="harness-number" onSubmit={send}>
        <input
          type="number"
          aria-label={s.label}
          min={s.min ?? undefined}
          max={s.max ?? undefined}
          value={now}
          disabled={busy}
          onChange={(e) => setTyped({ ...typed, [s.key]: e.target.value })}
        />
        <span>{s.unit}</span>
        <button type="submit" disabled={busy || now === s.value}>
          Set
        </button>
      </form>
    );
  };

  return (
    <section className="settings-section harness-settings" aria-label={project ? "Harness, for this project" : "Harness"}>
      <h3>Harness</h3>
      {view ? (
        <>
          <p className="muted small">{view.note}</p>
          <ul className="harness-gates" aria-label="The harness's settings">
            {view.settings.map((s) => (
              <li key={s.key}>
                <div className="harness-gate">
                  <span>{s.label}</span>
                  {control(s)}
                </div>
                <p className="muted small">
                  {s.note} Default: {s.defaultWords}.{s.inherited ? ` In your Settings: ${s.inherited}.` : ""}
                </p>
                {s.risk ? <p role="alert">{s.risk}</p> : null}
                {project && s.own ? (
                  <button type="button" disabled={busy} onClick={() => set(s.key, null)}>
                    Follow my settings
                  </button>
                ) : null}
              </li>
            ))}
          </ul>
          {view.changes.length > 0 ? (
            <ul className="change-list" aria-label="Newest changes">
              {view.changes.map((c) => (
                <li key={c} className="change">
                  <span>{c}</span>
                </li>
              ))}
            </ul>
          ) : null}
        </>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
