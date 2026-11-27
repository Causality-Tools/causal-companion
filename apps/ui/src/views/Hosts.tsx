import { useEffect, useState, type FormEvent } from "react";
import { Channel, commands, type Failure, type HostStateView, type HostView, type JobFrame, type PullOfferView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { JobProgress } from "./JobProgress";
import { notAnswering } from "./failures";

/** The catalogue's problem type for plain HTTP off a private network, which needs the person's yes. */
const PLAIN_HTTP = "models/plain-http-risk";
/** The catalogue's problem type for trusting, with Private projects, a host reached over plain HTTP through
 * the app's own Tailscale connection: the core's warning, which needs the person's yes once (S132). */
const PREVIEW_CONNECTION = "models/preview-connection-risk";

/** A pasted key, or none when the field is blank: the core checks and keeps it, the window never holds it after. */
const keyOrNone = (key: string) => (key.trim() === "" ? null : key);

/** A host's API key: set it, change it or remove it. The key goes to the core and is never shown again. */
function HostKey({ host, onHosts }: { host: HostView; onHosts: (hosts: HostView[]) => void }) {
  const [open, setOpen] = useState(false);
  const [key, setKey] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);
  const send = (apiKey: string | null) => {
    setFailure(null);
    commands
      .setHostKey(host.id, apiKey)
      .then((r) => {
        if (r.status === "error") return setFailure(r.error);
        setKey("");
        setOpen(false);
        onHosts(r.data);
      })
      .catch((e: unknown) => setFailure(notAnswering("The host's API key could not be changed", e)));
  };
  return (
    <div className="host-key">
      {host.hasApiKey ? <span className="muted">API key set</span> : null}
      {open ? (
        <form
          aria-label={`API key for ${host.baseUrl}`}
          onSubmit={(e) => {
            e.preventDefault();
            send(keyOrNone(key));
          }}
        >
          <label>
            API key
            <input type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} required />
          </label>
          <button type="submit">Save key</button>
          <button type="button" onClick={() => setOpen(false)}>
            Cancel
          </button>
        </form>
      ) : (
        <button type="button" onClick={() => setOpen(true)}>
          {host.hasApiKey ? "Change API key" : "Set API key"}
        </button>
      )}
      {host.hasApiKey && !open ? (
        <button type="button" onClick={() => send(null)}>
          Remove API key
        </button>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}

/** Pulls a model onto an Ollama host (S015): its name typed, then what the core read of it from Ollama's registry
 * (its size, its licence and what that limits), then the person's yes. Nothing pulls before the yes. The pull's
 * progress shows with Stop, counted against the size the offer said; a stopped pull keeps what arrived and pulling
 * again goes on. From the yes to the core's first frame nothing else can start a pull. View state only. */
function HostPull({ host, onPulled }: { host: HostView; onPulled: () => void }) {
  const [open, setOpen] = useState(false);
  const [model, setModel] = useState("");
  const [reading, setReading] = useState(false);
  const [offer, setOffer] = useState<PullOfferView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [pulled, setPulled] = useState<{ model: string; mb: number } | null>(null);
  const [starting, setStarting] = useState(false);
  const [frame, setFrame] = useState<JobFrame | null>(null);
  const [words, setWords] = useState<string | null>(null);
  const [job, setJob] = useState<number | null>(null);
  const running = starting || frame?.kind === "started" || frame?.kind === "progress";

  const read = (e: FormEvent) => {
    e.preventDefault();
    setFailure(null);
    setOffer(null);
    setReading(true);
    commands
      .pullOffer(model)
      .then((r) => (r.status === "ok" ? setOffer(r.data) : setFailure(r.error)))
      .catch((err: unknown) => setFailure(notAnswering("What the model is could not be read", err)))
      .finally(() => setReading(false));
  };

  const pull = (what: { model: string; mb: number }) => {
    if (running) return;
    setOffer(null);
    setOpen(false);
    setPulled(what);
    setFrame(null);
    setStarting(true);
    const channel = new Channel<JobFrame>();
    channel.onmessage = (f) => {
      if (f.kind === "started") {
        setWords(f.words);
        setJob(f.job);
      }
      setStarting(false);
      setFrame(f);
      if (f.kind === "finished") onPulled();
    };
    commands
      .pullModel(host.id, what.model, what.mb, channel)
      .then(setJob)
      .catch((err: unknown) => {
        setStarting(false);
        setFrame({ kind: "failed", failure: notAnswering("The model could not be pulled", err) });
      });
  };

  const close = () => {
    setOpen(false);
    setOffer(null);
    setFailure(null);
  };

  return (
    <div className="host-pull">
      {open ? (
        <form aria-label={`Pull a model onto ${host.baseUrl}`} onSubmit={read}>
          <label>
            Model, as Ollama names it
            <input type="text" autoComplete="off" value={model} onChange={(e) => setModel(e.target.value)} placeholder="qwen3:8b" required />
          </label>
          <button type="submit" disabled={reading}>
            {reading ? "Reading its size and licence…" : "Show its size and licence"}
          </button>
          <button type="button" onClick={close}>
            Cancel
          </button>
        </form>
      ) : (
        <button type="button" disabled={running} onClick={() => setOpen(true)}>
          Pull a model…
        </button>
      )}
      {failure ? <FailureNotice failure={failure} /> : null}
      {offer ? (
        <div className="sharing-change" role="alertdialog" aria-label={`Pull ${offer.model}`}>
          <p>
            Pull {offer.model}, {offer.size}, onto {host.baseUrl}? Licence: {offer.licence ?? "none it states"}.
          </p>
          {offer.licenceLimits ? <p className="licence-limits">{offer.licenceLimits}</p> : null}
          {offer.licenceText ? (
            <details>
              <summary>Read the licence</summary>
              <pre className="licence-text">{offer.licenceText}</pre>
            </details>
          ) : null}
          <div className="form-buttons">
            <button type="button" onClick={() => pull({ model: offer.model, mb: offer.mb })}>
              Pull
            </button>
            <button type="button" onClick={close}>
              Cancel
            </button>
          </div>
        </div>
      ) : null}
      {starting && pulled ? (
        <p className="muted" role="status">
          Starting the pull of {pulled.model}…
        </p>
      ) : null}
      {frame && pulled ? (
        <JobProgress
          words={words}
          frame={frame}
          onStart={() => pull(pulled)}
          onCancel={() => {
            if (job !== null) void commands.cancelJob(job);
          }}
          againWords="Pull again"
        />
      ) : null}
    </div>
  );
}

/** How often the tab reads what each host is doing, while it is seen: gently, as a host may be shared (S172). */
const STATE_EVERY_MS = 10_000;

/** Failed reads in a row that a host's last state is kept through; the next one says what is wrong. */
const HELD_THROUGH_MISSES = 2;

/** The last state read of each host and its failed reads since, kept while the tab is closed so that
 * reopening it shows them until the first check answers (S172). */
let lastRead: HostStateView[] = [];
let misses: Record<string, number> = {};

/** Forgets the last states read, for tests. */
export function forgetLastRead() {
  lastRead = [];
  misses = {};
}

/** A check's answer over the last states read: a read that failed in passing keeps a host's last
 * state, through HELD_THROUGH_MISSES of them in a row, so one dropped connection never hides Stop all. */
function merged(previous: HostStateView[], next: HostStateView[]): HostStateView[] {
  return next.map((s) => {
    if (!s.unread) {
      delete misses[s.id];
      return s;
    }
    const missed = (misses[s.id] ?? 0) + 1;
    misses[s.id] = missed;
    const before = previous.find((p) => p.id === s.id);
    return before && !before.unread && missed <= HELD_THROUGH_MISSES ? before : s;
  });
}

/** Whether the window is on screen: not while it is minimised or hidden. */
export function usePageShown(): boolean {
  const [shown, setShown] = useState(() => document.visibilityState !== "hidden");
  useEffect(() => {
    const changed = () => setShown(document.visibilityState !== "hidden");
    document.addEventListener("visibilitychange", changed);
    return () => document.removeEventListener("visibilitychange", changed);
  }, []);
  return shown;
}

/** What a host is doing now, in the core's words, and a stop-all that asks first where the host can stop. */
function HostNow({ state, onStopped }: { state: HostStateView | undefined; onStopped: () => void }) {
  const [asking, setAsking] = useState(false);
  const [said, setSaid] = useState<string | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  if (!state) return null;
  const stop = () => {
    setFailure(null);
    commands
      .stopAllOnHost(state.id)
      .then((r) => {
        setAsking(false);
        if (r.status === "error") return setFailure(r.error);
        setSaid(r.data);
        onStopped();
      })
      .catch((e: unknown) => setFailure(notAnswering("The host could not be asked to stop", e)));
  };
  return (
    <div className="host-now">
      <span className={state.answering ? "host-busy" : "host-busy failed"}>{state.words}</span>
      {state.canStopAll && !asking ? (
        <button type="button" onClick={() => setAsking(true)}>
          Stop all
        </button>
      ) : null}
      {asking ? (
        <span className="host-stop-ask" role="group" aria-label="Stop everything this host runs?">
          Stop everything this host runs? Answers in progress end without one.{" "}
          <button type="button" onClick={stop}>
            Yes, stop all
          </button>
          <button type="button" onClick={() => setAsking(false)}>
            Cancel
          </button>
        </span>
      ) : null}
      {!state.canStopAll && state.answering && state.stopAllWhyNot ? <span className="muted"> · cannot stop all: {state.stopAllWhyNot}</span> : null}
      {said ? <span className="muted"> {said}</span> : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}

/** The saved model hosts with what each was measured to do, and a form to add one. `seen` is false
 * while something covers the tab, such as a document open in the side panel. */
export function Hosts({ seen = true }: { seen?: boolean }) {
  const [hosts, setHosts] = useState<HostView[] | null>(null);
  const [listFailure, setListFailure] = useState<Failure | null>(null);
  const [url, setUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [plainYes, setPlainYes] = useState(false);
  const [busy, setBusy] = useState(false);
  const [addFailure, setAddFailure] = useState<Failure | null>(null);
  const [measuring, setMeasuring] = useState<string | null>(null);
  const [measureFailure, setMeasureFailure] = useState<{ id: string; failure: Failure } | null>(null);

  const load = () => {
    // The saved hosts at once, none asked, while every host is read (S322); a listing already in
    // place is kept.
    commands
      .savedHosts()
      .then((r) => {
        if (r.status === "ok") setHosts((before) => before ?? r.data);
      })
      .catch(() => undefined);
    commands
      .listHosts()
      .then((r) => {
        setListFailure(r.status === "ok" ? null : r.error);
        if (r.status === "ok") setHosts(r.data);
      })
      .catch((e: unknown) => setListFailure(notAnswering("The model hosts could not be listed", e)));
  };
  useEffect(load, []);

  // What each host is doing (S141), read when the tab is seen and every 10 s while it stays seen, each
  // check after the last one answers; nothing is read while it is covered or the window hidden (S172).
  const [states, setStates] = useState<HostStateView[]>(lastRead);
  const readStates = () =>
    commands
      .hostStates()
      .then((r) => {
        if (r.status !== "ok") return;
        lastRead = merged(lastRead, r.data);
        setStates(lastRead);
        // A host listed as not answering answers now: the core says to list the hosts again (S319).
        if (r.data.some((s) => s.relist)) load();
      })
      .catch(() => undefined);
  const shown = usePageShown();
  const looking = seen && shown;
  useEffect(() => {
    if (!looking) return;
    let stopped = false;
    let next: ReturnType<typeof setTimeout> | undefined;
    const check = () => {
      void readStates().then(() => {
        if (!stopped) next = setTimeout(check, STATE_EVERY_MS);
      });
    };
    check();
    return () => {
      stopped = true;
      clearTimeout(next);
    };
  }, [looking]);

  // Only a host the person trusts reads Private projects; the core keeps the choice with the host. A host
  // reached over plain HTTP through the app's own Tailscale connection is trusted only with the person's
  // yes to the core's warning (S132): the core refuses with the warning, shown on the host with its Yes.
  const [previewAsk, setPreviewAsk] = useState<{ id: string; words: string } | null>(null);
  const trust = (id: string, on: boolean, agreed = false) => {
    setPreviewAsk(null);
    commands
      .setHostTrust(id, on, agreed)
      .then((r) => {
        if (r.status === "ok") return setHosts(r.data);
        if (r.error.problem === PREVIEW_CONNECTION) return setPreviewAsk({ id, words: `${r.error.message} ${r.error.nextStep}` });
        setListFailure(r.error);
      })
      .catch((e: unknown) => setListFailure(notAnswering("The host's trust could not be changed", e)));
  };
  // The warning to show on a host: the one it came with, when Private projects already wait for the yes, or
  // the one the core just answered a tick with.
  const previewWords = (h: HostView) => h.previewWarning ?? (previewAsk?.id === h.id ? previewAsk.words : null);

  // Pins a role to this model, or unpins it; the core keeps the pin and says where each role now goes.
  const pin = (hostId: string, model: string, role: string, on: boolean) => {
    (on ? commands.setRolePin(role, hostId, model) : commands.clearRolePin(role))
      .then((r) => (r.status === "ok" ? setHosts(r.data) : setListFailure(r.error)))
      .catch((e: unknown) => setListFailure(notAnswering("The role could not be pinned", e)));
  };

  // Asks a model to think harder or less; the core keeps the choice and lists the hosts again.
  const setEffort = (hostId: string, model: string, effort: string) => {
    commands
      .setModelEffort(hostId, model, effort)
      .then((r) => (r.status === "ok" ? setHosts(r.data) : setListFailure(r.error)))
      .catch((e: unknown) => setListFailure(notAnswering("The thinking effort could not be changed", e)));
  };

  // Measures a host's chat models again and puts the host as the core now sees it in place of its row.
  const measure = (id: string) => {
    setMeasuring(id);
    setMeasureFailure(null);
    commands
      .remeasureHost(id)
      .then((r) =>
        r.status === "ok"
          ? setHosts((hs) => (hs ?? []).map((h) => (h.id === id ? r.data : h)))
          : setMeasureFailure({ id, failure: r.error }),
      )
      .catch((e: unknown) => setMeasureFailure({ id, failure: notAnswering("The host could not be measured again", e) }))
      .finally(() => setMeasuring(null));
  };

  const add = (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setAddFailure(null);
    commands
      .addHost(url, plainYes, keyOrNone(apiKey))
      .then((r) => {
        if (r.status === "error") return setAddFailure(r.error);
        setUrl("");
        setApiKey("");
        setPlainYes(false);
        load();
      })
      .catch((err: unknown) => setAddFailure(notAnswering("The host could not be added", err)))
      .finally(() => setBusy(false));
  };

  return (
    <section className="hosts" aria-label="Model hosts">
      <h2>Model hosts</h2>
      {listFailure ? <FailureNotice failure={listFailure} /> : null}
      {hosts && hosts.length === 0 ? <p className="empty">No model hosts yet</p> : null}
      <ul className="host-list">
        {(hosts ?? []).map((h) => (
          <li key={h.id} className="host">
            <span className="host-url">{h.baseUrl}</span>
            <span className="host-server muted">{h.server}</span>
            {h.reading ? (
              <span className="host-state muted">Reading…</span>
            ) : (
              <span className={h.reachable ? "host-state" : "host-state failed"}>{h.reachable ? "Answering" : "Not answering"}</span>
            )}
            {h.reachable || h.reading ? null : (
              <span className="host-why" role="group" aria-label={`Why ${h.baseUrl} is not answering`}>
                {h.problem ? <span className="muted">{h.problem} </span> : null}
                <button type="button" onClick={load}>
                  Try again
                </button>
              </span>
            )}
            <label className="host-trust">
              <input type="checkbox" checked={h.trustedForPrivate} onChange={(e) => trust(h.id, e.target.checked)} />
              Trust with Private projects
            </label>
            {previewWords(h) ? (
              <div className="host-preview" role="group" aria-label={`Private projects through the app's own Tailscale connection to ${h.baseUrl}`}>
                <p>
                  {h.previewWarning ? "Private projects are not sent to it yet. " : ""}
                  {previewWords(h)}
                </p>
                <button type="button" onClick={() => trust(h.id, true, true)}>
                  Yes, trust it with Private projects through this connection
                </button>
              </div>
            ) : null}
            <HostNow state={states.find((s) => s.id === h.id)} onStopped={() => void readStates()} />
            <HostKey host={h} onHosts={setHosts} />
            {h.canPull ? <HostPull host={h} onPulled={load} /> : null}
            {h.models.length === 0 && !h.reading ? <span className="muted">No models found</span> : null}
            <ul className="host-models">
              {h.models.map((m) => (
                <li key={m.name}>
                  <strong>{m.name}</strong>
                  {m.roles.length > 0 ? <span> · {m.roles.join(", ")}</span> : null}
                  {m.abilities.length > 0 ? <span className="muted"> · {m.abilities.join(", ")}</span> : null}
                  {(m.pins ?? []).some((p) => p.pinned) ? (
                    <span className="model-pinned">
                      {" "}
                      · pinned: {(m.pins ?? []).filter((p) => p.pinned).map((p) => p.words).join(", ")}
                    </span>
                  ) : null}
                  {(m.efforts ?? []).length > 0 ? (
                    <label className="model-effort">
                      {" "}
                      Thinking effort{" "}
                      <select
                        value={(m.efforts ?? []).find((e) => e.chosen)?.effort ?? ""}
                        onChange={(e) => setEffort(h.id, m.name, e.target.value)}
                      >
                        {(m.efforts ?? []).map((e) => (
                          <option key={e.effort} value={e.effort}>
                            {e.words}
                          </option>
                        ))}
                      </select>
                    </label>
                  ) : null}
                  {(m.pins ?? []).length > 0 ? (
                    <details className="model-pins">
                      <summary>Pin roles</summary>
                      <fieldset aria-label={`Roles pinned to ${m.name} on ${h.baseUrl}`}>
                        {(m.pins ?? []).map((p) => (
                          <label key={p.role}>
                            <input type="checkbox" checked={p.pinned} onChange={(e) => pin(h.id, m.name, p.role, e.target.checked)} />
                            {p.words}
                          </label>
                        ))}
                      </fieldset>
                    </details>
                  ) : null}
                </li>
              ))}
            </ul>
            {h.models.some((m) => m.needsMeasuring === true) || measuring === h.id ? (
              <button type="button" className="host-measure" disabled={measuring !== null} onClick={() => measure(h.id)}>
                {measuring === h.id ? "Measuring…" : "Measure again"}
              </button>
            ) : null}
            {measureFailure?.id === h.id ? <FailureNotice failure={measureFailure.failure} /> : null}
          </li>
        ))}
      </ul>
      <form className="host-add" aria-label="Add a model host" onSubmit={add}>
        <label>
          Address
          <input
            type="text"
            inputMode="url"
            autoCapitalize="off"
            spellCheck={false}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder="localhost:11434, or a tailnet name such as spark-1:31434"
            required
          />
        </label>
        <label>
          API key <span className="muted">(only for a server started with one)</span>
          <input type="password" autoComplete="off" value={apiKey} onChange={(e) => setApiKey(e.target.value)} />
        </label>
        {addFailure ? <FailureNotice failure={addFailure} /> : null}
        {addFailure?.problem === PLAIN_HTTP || plainYes ? (
          <label className="plain-yes">
            <input type="checkbox" checked={plainYes} onChange={(e) => setPlainYes(e.target.checked)} />
            Yes, use plain HTTP with this host: what is sent to it can be read on the way.
          </label>
        ) : null}
        <button type="submit" disabled={busy}>
          {busy ? "Adding and measuring it…" : "Add host"}
        </button>
      </form>
    </section>
  );
}
