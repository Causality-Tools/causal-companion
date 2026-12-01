import { useState } from "react";
import type { Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";

export type WikiEditorProps = {
  /** A new page, which takes a title; or a page of the person's, opened as its file holds it. */
  page: { kind: "new" } | { kind: "edit"; title: string; text: string };
  /** Why the last save was refused or failed: shown beside the fields, the text kept as typed. */
  failure: Failure | null;
  /** A save is with the core. */
  saving: boolean;
  onSave: (title: string, text: string) => void;
  /** Leave without saving. Asked first here when anything was typed. */
  onLeave: () => void;
};

/**
 * The Wiki view's editor (S216): a page of the person's own, in plain Markdown. Save hands the text to the
 * core, which writes the page's file and reads it back; the window parses nothing. A save that fails says why
 * beside the fields and keeps what was typed. Leaving with unsaved text asks first.
 */
export function WikiEditor({ page, failure, saving, onSave, onLeave }: WikiEditorProps) {
  const [title, setTitle] = useState("");
  const [text, setText] = useState(page.kind === "edit" ? page.text : "");
  const [leaving, setLeaving] = useState(false);
  const typed = page.kind === "edit" ? text !== page.text : title.trim() !== "" || text.trim() !== "";
  const ready = text.trim() !== "" && (page.kind === "edit" || title.trim() !== "");
  return (
    <form
      className="wiki-editor"
      aria-label={page.kind === "new" ? "New Wiki page" : `Edit ${page.title}`}
      onSubmit={(e) => {
        e.preventDefault();
        if (ready && !saving) onSave(title, text);
      }}
    >
      <h2>{page.kind === "new" ? "New page" : page.title}</h2>
      <p className="muted small">
        {page.kind === "new"
          ? "A page of your own, kept as a Markdown file in the Wiki's folder. A map never writes over it."
          : "Your page, as its file holds it, in Markdown."}
      </p>
      {page.kind === "new" ? (
        <label className="wiki-editor-field">
          Title
          <input aria-label="Page title" value={title} onChange={(e) => setTitle(e.target.value)} placeholder="House style" />
        </label>
      ) : null}
      <label className="wiki-editor-field">
        Text
        <textarea aria-label="Page text" value={text} onChange={(e) => setText(e.target.value)} rows={18} spellCheck />
      </label>
      {failure ? <FailureNotice failure={failure} /> : null}
      {leaving ? (
        <div className="wiki-editor-acts" role="group" aria-label="Leave without saving?">
          <span>Leave without saving what you typed?</span>
          <button type="button" onClick={onLeave}>
            Leave without saving
          </button>
          <button type="button" onClick={() => setLeaving(false)}>
            Keep editing
          </button>
        </div>
      ) : (
        <div className="wiki-editor-acts">
          <button type="submit" className="primary" disabled={!ready || saving}>
            {saving ? "Saving…" : "Save"}
          </button>
          <button type="button" onClick={() => (typed ? setLeaving(true) : onLeave())}>
            Cancel
          </button>
        </div>
      )}
    </form>
  );
}
