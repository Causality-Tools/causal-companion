// Spike S4 (S084): eigenpal's open core in the window, under the window's CSP and Trusted Types as they are.
// Not the app: a page the editor-spike example serves, which opens each file the core hands it, saves it
// once unedited and once after one edit made through the editor, and hands every byte back to the core.
// What the window refuses (a CSP violation, an error, a font that would not load) is reported to the core,
// never worked around here. Run it with `node scripts/editor-spike.mjs`.
import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { DocxEditor, useFonts, type DocxEditorRef } from "@docx-editor.dev/react";
import { packagedFonts } from "@docx-editor.dev/fonts";
import "@docx-editor.dev/core/styles/editor.css";
import "@docx-editor.dev/react/styles.css";

import { note } from "./probe";

// Fonts come over IPC from the core, so `connect-src` stays as it is; each font names its file only.
async function ipcFetch(input: RequestInfo | URL): Promise<Response> {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  const file = decodeURIComponent(url.split("/").pop() ?? "");
  try {
    const bytes = await invoke<ArrayBuffer>("spike_font", { file });
    note("font", { file, bytes: bytes.byteLength });
    return new Response(bytes, { status: 200, headers: { "content-type": "font/ttf" } });
  } catch (e) {
    note("font_failed", { file, why: String(e) });
    return new Response(null, { status: 404 });
  }
}

const READY_WITHIN_MS = 45_000;
// The edit: the first "the" (or else the first "a") in the body, as a person might change a word.
const EDIT_WORDS = ["the", "a"];
const ROUNDS = ["unedited", "edited"] as const;

// One job a file and round. The file's index goes with every call, so a save always meets its original.
type Job = { index: number; name: string; bytes: Uint8Array; round: (typeof ROUNDS)[number]; opened: number };

function Spike() {
  const ref = useRef<DocxEditorRef>(null);
  const fonts = useFonts(packagedFonts({ fetcher: ipcFetch as typeof fetch, onFailure: (f) => note("font_failure", f) }));
  const [job, setJob] = useState<Job | null>(null);
  const [status, setStatus] = useState("Starting");
  const handled = useRef<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  async function start(index: number, round: Job["round"]) {
    if (timer.current) clearTimeout(timer.current);
    const name = await invoke<string | null>("spike_name", { index });
    if (name === null) {
      setJob(null);
      setStatus("Done");
      await invoke("spike_done");
      return;
    }
    const buf = await invoke<ArrayBuffer>("spike_file", { index });
    const next: Job = { index, name, bytes: new Uint8Array(buf), round, opened: performance.now() };
    setStatus(`Opening ${name} (${round})`);
    setJob(next);
    timer.current = setTimeout(() => {
      if (handled.current === key(next)) return;
      handled.current = key(next);
      note("not_ready", { file: name, round, afterMs: READY_WITHIN_MS });
      void invoke("spike_saved_none", { index, round, why: "not ready" }).then(() => after(next));
    }, READY_WITHIN_MS);
  }

  function after(j: Job) {
    return j.round === "unedited" ? start(j.index, "edited") : start(j.index + 1, "unedited");
  }

  useEffect(() => {
    void start(0, "unedited");
  }, []);

  async function ready(j: Job) {
    if (handled.current === key(j)) return;
    handled.current = key(j);
    if (timer.current) clearTimeout(timer.current);
    const readyMs = Math.round(performance.now() - j.opened);
    // Let the packaged fonts arrive and the document settle before reading or saving it.
    await new Promise((r) => setTimeout(r, 2500));
    const editor = ref.current?.getEditor();
    // The pages as the editor laid them out, to set beside the count Word saved in the file.
    const layout = {
      painted: document.querySelectorAll(".docx-page").length,
      indicator: document.querySelector(".docx-editor-shell__page-indicator")?.textContent ?? null,
    };
    let edit: unknown = null;
    if (j.round === "edited") {
      edit = { none: "no word to edit" };
      for (const word of EDIT_WORDS) {
        const matches = editor?.findMatches(word, { matchCase: true, wholeWord: true }) ?? [];
        if (matches.length > 0) {
          const result = editor!.exec({ type: "replaceMatch", match: matches[0], text: `${word} [edited in the app]` });
          edit = { word, matches: matches.length, result };
          break;
        }
      }
    }
    const t0 = performance.now();
    let bytes: ArrayBuffer | null = null;
    try {
      bytes = (await ref.current?.save()) ?? null;
    } catch (e) {
      note("save_failed", { file: j.name, round: j.round, why: String(e) });
    }
    const saveMs = Math.round(performance.now() - t0);
    if (bytes) {
      await invoke("spike_saved", new Uint8Array(bytes), {
        headers: {
          "x-index": String(j.index),
          "x-round": j.round,
          "x-detail": encodeURIComponent(JSON.stringify({ readyMs, saveMs, edit, layout })),
        },
      });
    } else {
      await invoke("spike_saved_none", { index: j.index, round: j.round, why: "save gave nothing" });
    }
    await after(j);
  }

  return (
    <div style={{ height: "100vh", display: "flex", flexDirection: "column" }}>
      <p style={{ margin: 4, font: "12px system-ui" }}>{status}</p>
      {job ? (
        <div style={{ flex: 1, minHeight: 0 }}>
          <DocxEditor
            key={key(job)}
            ref={ref}
            document={job.bytes}
            mode="edit"
            author="Spike S4"
            fonts={fonts}
            onReady={() => void ready(job)}
            onFontError={(e) => note("font_error", { file: job.name, code: (e as { code?: string }).code })}
            renderOpenFailureActions={(context) => {
              note("open_failure", { file: job.name, context: JSON.stringify(context).slice(0, 2000) });
              return null;
            }}
          />
        </div>
      ) : null}
    </div>
  );
}

const key = (j: Job) => `${j.index}:${j.round}`;

// No StrictMode: its second mount would open each file twice.
createRoot(document.getElementById("root")!).render(<Spike />);
