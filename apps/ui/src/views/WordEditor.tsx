import { useEffect, useMemo, useRef, useState } from "react";
import { DocxEditor, useFonts, type DocxEditorRef } from "@docx-editor.dev/react";
import { packagedFonts } from "@docx-editor.dev/fonts";
import "@docx-editor.dev/core/styles/editor.css";
import "@docx-editor.dev/react/styles.css";
import { commands, type ClaimStateView, type EditorSettingsView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** What each anchored claim's state means to the person (S090). */
export function claimWords(state: string): string {
  switch (state) {
    case "standing":
      return "Stands on its sources";
    case "edited":
      return "Edited by you; check the source";
    default:
      return "No longer tracked";
  }
}

/**
 * The editor's fonts come from the app's own bundled files through the core; nothing is fetched (S084). The
 * editor asks by the font file's address; only its name is passed on.
 */
async function bundledFont(input: RequestInfo | URL): Promise<Response> {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  const file = decodeURIComponent(url.split("/").pop() ?? "");
  const r = await commands.editorFont(file);
  return r.status === "ok" ? new Response(new Uint8Array(r.data)) : new Response(null, { status: 404 });
}

export type WordEditorProps = { project: string; doc: string; title: string; onClose: () => void };

/**
 * A Word document in eigenpal's open-core editor, beside the claims the app anchored in it (S090, ADR 0079).
 * Saving hands the bytes to the core, which writes a new version beside the original and reads its claims
 * again; a save whose edit falls in another party's tracked change is refused, with Word one click away.
 */
export default function WordEditor({ project, doc, title, onClose }: WordEditorProps) {
  const ref = useRef<DocxEditorRef>(null);
  const fonts = useFonts(useMemo(() => packagedFonts({ fetcher: bundledFont as typeof fetch }), []));
  const [bytes, setBytes] = useState<Uint8Array | null>(null);
  const [claims, setClaims] = useState<ClaimStateView[]>([]);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const [settings, setSettings] = useState<EditorSettingsView | null>(null);

  useEffect(() => {
    let live = true;
    commands
      .wordDocument(project, doc)
      .then((r) => {
        if (!live) return;
        if (r.status === "ok") {
          setBytes(new Uint8Array(r.data.bytes));
          setClaims(r.data.claims);
        } else setFailure(r.error);
      })
      .catch((e: unknown) => live && setFailure(notAnswering("The document could not be opened", e)));
    commands
      .editorSettings()
      .then((r) => live && r.status === "ok" && setSettings(r.data))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [project, doc]);

  async function save() {
    setFailure(null);
    setSaved(null);
    const buf = await ref.current?.save();
    if (!buf) return;
    const r = await commands.saveWordVersion(project, doc, Array.from(new Uint8Array(buf)));
    if (r.status === "ok") {
      setClaims(r.data.claims);
      setSaved(r.data.file);
    } else setFailure(r.error);
  }

  async function openInWord() {
    const r = await commands.openInWord(project, doc);
    if (r.status === "error") setFailure(r.error);
  }

  async function change(next: EditorSettingsView) {
    // The core records them and reloads the window, whose CSP then takes them (ADR 0080).
    const r = await commands.setEditorSettings(next);
    if (r.status === "ok") setSettings(r.data);
    else setFailure(r.error);
  }

  return (
    <section className="word-editor" aria-label={`Editing: ${title}`}>
      <header className="document-head">
        <h2 className="document-title">{title}</h2>
        <div className="word-actions">
          <button type="button" onClick={() => void save()} disabled={bytes === null}>
            Save as a new version
          </button>
          <button type="button" onClick={() => void openInWord()}>
            Open in Word
          </button>
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
      </header>
      {settings ? (
        <fieldset className="word-settings">
          <legend>Editor settings (the window reloads)</legend>
          <label>
            <input type="checkbox" checked={settings.pictures} onChange={(e) => void change({ ...settings, pictures: e.target.checked })} />
            Show pictures in documents
          </label>
          <label>
            <input type="checkbox" checked={settings.harfbuzz} onChange={(e) => void change({ ...settings, harfbuzz: e.target.checked })} />
            Shape text with HarfBuzz (lets the window run WebAssembly)
          </label>
        </fieldset>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
      {saved ? <p className="saved">{`Saved as ${saved}`}</p> : null}
      <div className="word-body">
        <div className="word-page">
          {bytes === null ? (
            <p className="empty">Opening the document…</p>
          ) : (
            <DocxEditor ref={ref} document={bytes} mode="edit" fonts={fonts} author="You" />
          )}
        </div>
        <aside className="word-claims" aria-label="Claims">
          <h3>Claims</h3>
          {claims.length === 0 ? (
            <p className="empty">No claim of the app's is anchored in this document.</p>
          ) : (
            <ol>
              {claims.map((c) => (
                <li key={c.id} className={`claim-${c.state}`}>
                  <span className="claim-text">{c.text ?? c.id}</span>
                  <span className="claim-state">{claimWords(c.state)}</span>
                </li>
              ))}
            </ol>
          )}
        </aside>
      </div>
    </section>
  );
}
