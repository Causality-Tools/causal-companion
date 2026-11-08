import { useEffect, useState } from "react";
import { commands, type EditorSettingsView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** The Word editor's two settings, in Settings (ADR 0080, S164): the core records them and reloads the window. */
export function EditorSettings() {
  const [settings, setSettings] = useState<EditorSettingsView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  useEffect(() => {
    commands
      .editorSettings()
      .then((r) => (r.status === "ok" ? setSettings(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The editor's settings could not be read", e)));
  }, []);
  const change = (next: EditorSettingsView) => {
    commands
      .setEditorSettings(next)
      .then((r) => (r.status === "ok" ? setSettings(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The editor's settings could not be saved", e)));
  };
  return (
    <section className="settings-section" aria-label="Editor">
      <h3>Editor</h3>
      {settings ? (
        <>
          <label className="check">
            <input type="checkbox" checked={settings.pictures} onChange={(e) => change({ ...settings, pictures: e.target.checked })} />
            Show pictures in documents
          </label>
          <label className="check">
            <input type="checkbox" checked={settings.harfbuzz} onChange={(e) => change({ ...settings, harfbuzz: e.target.checked })} />
            Shape text with HarfBuzz (lets the window run WebAssembly)
          </label>
          <p className="muted small">The window reloads when either changes.</p>
        </>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
