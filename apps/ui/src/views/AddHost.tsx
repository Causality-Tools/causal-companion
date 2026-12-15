import { useEffect, useRef, useState, useSyncExternalStore, type FormEvent } from "react";
import { Channel, commands, type Failure, type HostStepView, type KeyFileView, type NewHostView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** The catalogue's problem type for plain HTTP off a private network, which needs the person's yes. */
const PLAIN_HTTP = "models/plain-http-risk";

/** What is asked for while a host is added: kept outside the page, since adding takes minutes and goes on when
 * Settings is closed. Never holds a key. */
interface Adding {
  /** The address being added, or null. */
  url: string | null;
  step: HostStepView | null;
  failure: Failure | null;
  /** How many were added, so the form is blank again when one is. */
  added: number;
  /** How many adds ended, so a listing is read again: one that failed late may have left its host saved. */
  ended: number;
  /** A host added whose trust waits for the person's yes to this warning (S132). */
  asks: { id: string; words: string } | null;
}

const NOTHING: Adding = { url: null, step: null, failure: null, added: 0, ended: 0, asks: null };
let adding: Adding = NOTHING;
const watching = new Set<() => void>();
const now = () => adding;
const change = (next: Partial<Adding>) => {
  adding = { ...adding, ...next };
  watching.forEach((w) => w());
};
const watch = (w: () => void) => {
  watching.add(w);
  return () => void watching.delete(w);
};

/** The host being added, as any page sees it. */
export const useAdding = (): Adding => useSyncExternalStore(watch, now);

/** The warning a host came with was answered. */
export const trustAnswered = () => change({ asks: null });

/** Forgets what is being added, for tests. */
export function forgetAdding() {
  adding = NOTHING;
}

/** Adds a host, telling every page that watches how far it is. */
function addHost(host: NewHostView) {
  change({ url: host.url.trim(), step: null, failure: null });
  const steps = new Channel<HostStepView>();
  steps.onmessage = (step) => change({ step });
  commands
    .addHost(host, steps)
    .then((r) => {
      if (r.status === "error") return change({ url: null, step: null, failure: r.error, ended: adding.ended + 1 });
      const asks = r.data.trustAsks;
      change({ url: null, step: null, added: adding.added + 1, ended: adding.ended + 1, asks: asks ? { id: r.data.host.id, words: asks } : adding.asks });
    })
    .catch((e: unknown) => change({ url: null, step: null, failure: notAnswering("The host could not be added", e), ended: adding.ended + 1 }));
}

/** How far measuring is: the core's words, and a bar where the measures are counted. */
export function MeasuringStep({ step, before }: { step: HostStepView | null; before: string }) {
  return (
    <div className="host-step" role="status">
      <p>{step?.words ?? before}…</p>
      {step && step.total > 0 ? <progress max={step.total} value={step.done} aria-label="Measured so far" /> : <progress aria-label="Working" />}
    </div>
  );
}

/** A server's key: pasted into a hidden field, or read by the core from the file that holds it. */
export function KeyField({ text, onText, file, onFile, hint }: { text: string; onText: (key: string) => void; file: KeyFileView | null; onFile: (file: KeyFileView | null) => void; hint?: string }) {
  const [failure, setFailure] = useState<Failure | null>(null);
  const choose = () => {
    setFailure(null);
    commands
      .pickKeyFile()
      .then((r) => {
        if (r.status === "error") return setFailure(r.error);
        if (!r.data) return;
        onText("");
        onFile(r.data);
      })
      .catch((e: unknown) => setFailure(notAnswering("The file dialog could not be opened", e)));
  };
  return (
    <div className="key-field">
      {file ? (
        <p>
          <span className="muted">API key</span> from the file <strong>{file.name}</strong>{" "}
          <button type="button" onClick={() => onFile(null)}>
            Paste it instead
          </button>
        </p>
      ) : (
        <>
          <label>
            <span>API key {hint ? <span className="muted">{hint}</span> : null}</span>
            <input type="password" autoComplete="off" value={text} onChange={(e) => onText(e.target.value)} />
          </label>
          <button type="button" onClick={choose}>
            Choose its file…
          </button>
        </>
      )}
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}

/**
 * Adds a model host in one step (S423): its address, its key where it has one, and whether the person trusts it
 * with Private projects. The core finds its models and measures them, each step told as it starts; it goes on when
 * the page is closed, and the page finds it again when it is opened. View state only.
 */
export function AddHost({ first }: { first: boolean }) {
  const [url, setUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [keyFile, setKeyFile] = useState<KeyFileView | null>(null);
  const [trust, setTrust] = useState(false);
  const [plainYes, setPlainYes] = useState(false);
  const { url: busy, step, failure, added } = useAdding();
  // With a host there already the form is folded under a button, unless an add from it failed.
  const [open, setOpen] = useState(false);

  // The form is blank again once its host is there: a key never stays in the window.
  const before = useRef(added);
  useEffect(() => {
    if (before.current === added) return;
    before.current = added;
    setUrl("");
    setApiKey("");
    setKeyFile(null);
    setTrust(false);
    setPlainYes(false);
    setOpen(false);
  }, [added]);

  const add = (e: FormEvent) => {
    e.preventDefault();
    addHost({ url, acceptPlainHttp: plainYes, apiKey: apiKey.trim() === "" ? null : apiKey, keyFile: keyFile?.id ?? null, trust });
  };

  if (busy !== null)
    return (
      <div className="host-add" role="group" aria-label={`Adding ${busy}`}>
        <h3>Adding {busy}</h3>
        <MeasuringStep step={step} before="Finding its models" />
        <p className="muted small">A chat model takes two or three minutes, once. You can leave this page: it carries on.</p>
      </div>
    );
  if (!first && !open && !failure)
    return (
      <div className="host-add">
        <button type="button" className="host-add-open" onClick={() => setOpen(true)}>
          Add another model host…
        </button>
      </div>
    );
  return (
    <form className="host-add" aria-label="Add a model host" onSubmit={add}>
      <h3>{first ? "Add a model host" : "Add another model host"}</h3>
      {first ? <p className="muted">A host is a machine that serves models: one of yours, or this computer.</p> : null}
      <label>
        Address
        <input type="text" inputMode="url" autoCapitalize="off" autoCorrect="off" spellCheck={false} value={url} onChange={(e) => setUrl(e.target.value)} placeholder="gpu-box:8888" required />
      </label>
      <p className="muted small">The machine's name or address, and its port. For Ollama on this computer, localhost:11434.</p>
      <KeyField text={apiKey} onText={setApiKey} file={keyFile} onFile={setKeyFile} hint="(only for a server started with one)" />
      <label className="check">
        <input type="checkbox" checked={trust} onChange={(e) => setTrust(e.target.checked)} />
        <span>
          Trust it with Private projects <span className="muted">Only for a machine you control. You can change this later.</span>
        </span>
      </label>
      {failure ? <FailureNotice failure={failure} /> : null}
      {failure?.problem === PLAIN_HTTP || plainYes ? (
        <label className="check plain-yes">
          <input type="checkbox" checked={plainYes} onChange={(e) => setPlainYes(e.target.checked)} />
          Yes, use plain HTTP with this host: what is sent to it can be read on the way.
        </label>
      ) : null}
      <div className="form-buttons">
        <button type="submit" className="primary">
          Add host
        </button>
        {first ? null : (
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              setApiKey("");
              setKeyFile(null);
              change({ failure: null });
            }}
          >
            Cancel
          </button>
        )}
      </div>
    </form>
  );
}
