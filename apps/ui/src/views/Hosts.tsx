import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  Channel,
  commands,
  type Failure,
  type HostStateView,
  type HostStepView,
  type HostView,
  type JobFrame,
  type KeyFileView,
  type ModelView,
  type PullOfferView,
} from "../bindings";
import { AddHost, KeyField, MeasuringStep, trustAnswered, useAdding } from "./AddHost";
import { FailureNotice } from "./FailureNotice";
import { JobProgress } from "./JobProgress";
import { ModelsReady } from "./ModelsReady";
import { notAnswering } from "./failures";
import { usePageShown } from "./pageShown";

/** The catalogue's problem type for trusting, with Private projects, a host reached over plain HTTP through
 * the app's own Tailscale connection: the core's warning, which needs the person's yes once (S132). */
const PREVIEW_CONNECTION = "models/preview-connection-risk";

/** A pasted key, or none when the field is blank: the core checks and keeps it, the window never holds it after. */
const keyOrNone = (key: string) => (key.trim() === "" ? null : key);

/** A host's API key: set it, change it or remove it. The key goes to the core and is never shown again. */
function HostKey({ host, onHosts }: { host: HostView; onHosts: (hosts: HostView[]) => void }) {
  const [open, setOpen] = useState(false);
  const [key, setKey] = useState("");
  const [file, setFile] = useState<KeyFileView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const send = (apiKey: string | null, keyFile: number | null) => {
    setFailure(null);
    commands
      .setHostKey(host.id, apiKey, keyFile)
      .then((r) => {
        if (r.status === "error") return setFailure(r.error);
        setKey("");
        setFile(null);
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
            send(keyOrNone(key), file?.id ?? null);
          }}
        >
          <KeyField text={key} onText={setKey} file={file} onFile={setFile} />
          <button type="submit" disabled={!file && keyOrNone(key) === null}>
            Save key
          </button>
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
        <button type="button" onClick={() => send(null, null)}>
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

/** Removes a host, its key and its measurements, after the person's yes (S423). The models on it are untouched. */
function HostRemove({ host, onHosts }: { host: HostView; onHosts: (hosts: HostView[]) => void }) {
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const remove = () => {
    setBusy(true);
    setFailure(null);
    commands
      .removeHost(host.id)
      .then((r) => (r.status === "ok" ? onHosts(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The host could not be removed", e)))
      .finally(() => setBusy(false));
  };
  return (
    <div className="host-remove">
      {asking ? (
        <span role="group" aria-label={`Remove ${nameOf(host)}?`}>
          Remove {nameOf(host)} from the app? Its key and measurements go with it; its models stay where they are.{" "}
          <button type="button" disabled={busy} onClick={remove}>
            {busy ? "Removing…" : "Yes, remove it"}
          </button>{" "}
          <button type="button" onClick={() => setAsking(false)}>
            Cancel
          </button>
        </span>
      ) : (
        <button type="button" onClick={() => setAsking(true)}>
          Remove this host…
        </button>
      )}
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}

/** What the hosts are set up as, so what the app has is read again when that changes, and not each time they
 * are listed: a check that takes a minute outlives a listing. */
const setUpOf = (hosts: HostView[] | null) =>
  JSON.stringify((hosts ?? []).map((h) => [h.id, h.trustedForPrivate, h.hasApiKey, h.previewWarning, h.models.map((m) => [m.name, m.abilities, m.needsMeasuring, m.pins])]));

/** A host as a person calls it: the machine's name, or its address where it has no other. */
const nameOf = (h: HostView) => h.name || h.baseUrl;

/** A model's measured abilities, and what the person may set on it: its thinking effort and the roles pinned to it. */
function ModelDetail({
  host,
  model: m,
  onPin,
  onEffort,
}: {
  host: HostView;
  model: ModelView;
  onPin: (model: string, role: string, on: boolean) => void;
  onEffort: (model: string, effort: string) => void;
}) {
  const pins = m.pins ?? [];
  const efforts = m.efforts ?? [];
  return (
    <li>
      <strong>{m.name}</strong>
      {m.roles.length > 0 ? <span> · {m.roles.join(", ")}</span> : null}
      {m.abilities.length > 0 ? <span className="muted"> · {m.abilities.join(", ")}</span> : null}
      {pins.some((p) => p.pinned) ? (
        <span className="model-pinned">
          {" "}
          · pinned:{" "}
          {pins
            .filter((p) => p.pinned)
            .map((p) => p.words)
            .join(", ")}
        </span>
      ) : null}
      {efforts.length > 0 ? (
        <label className="model-effort">
          {" "}
          Thinking effort{" "}
          <select value={efforts.find((e) => e.chosen)?.effort ?? ""} onChange={(e) => onEffort(m.name, e.target.value)}>
            {efforts.map((e) => (
              <option key={e.effort} value={e.effort}>
                {e.words}
              </option>
            ))}
          </select>
        </label>
      ) : null}
      {pins.length > 0 ? (
        <details className="model-pins">
          <summary>Pin roles</summary>
          <fieldset aria-label={`Roles pinned to ${m.name} on ${host.baseUrl}`}>
            {pins.map((p) => (
              <label key={p.role}>
                <input type="checkbox" checked={p.pinned} onChange={(e) => onPin(m.name, p.role, e.target.checked)} />
                {p.words}
              </label>
            ))}
          </fieldset>
        </details>
      ) : null}
    </li>
  );
}

/**
 * The model hosts, in Settings, Models: what the app has to work with, each host with what its models do in a line,
 * and a form to add one (S423). Everything else about a host, its address, what it is doing, its key, its models'
 * measures, pins and thinking, and removing it, is folded under it. `seen` is false while something covers the tab,
 * such as a document open in the side panel.
 */
export function Hosts({ seen = true }: { seen?: boolean }) {
  const [hosts, setHosts] = useState<HostView[] | null>(null);
  const [listFailure, setListFailure] = useState<Failure | null>(null);
  const [measuring, setMeasuring] = useState<{ id: string; step: HostStepView | null } | null>(null);
  const [measureFailure, setMeasureFailure] = useState<{ id: string; failure: Failure } | null>(null);
  const { ended, asks } = useAdding();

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
  // A host added, here or while this page was closed, is listed as soon as it is there.
  const listed = useRef(ended);
  useEffect(() => {
    if (listed.current === ended) return;
    listed.current = ended;
    load();
  }, [ended]);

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
    if (asks?.id === id) trustAnswered();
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
  // the one the core just answered a tick with, here or as it was added.
  const previewWords = (h: HostView) => h.previewWarning ?? [previewAsk, asks].find((a) => a?.id === h.id)?.words ?? null;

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

  // Measures a host's models again, each step told as it starts, and puts the host as the core now sees it in
  // place of its row.
  const measure = (id: string) => {
    setMeasuring({ id, step: null });
    setMeasureFailure(null);
    const steps = new Channel<HostStepView>();
    steps.onmessage = (step) => setMeasuring((m) => (m?.id === id ? { id, step } : m));
    commands
      .remeasureHost(id, steps)
      .then((r) =>
        r.status === "ok"
          ? setHosts((hs) => (hs ?? []).map((h) => (h.id === id ? r.data : h)))
          : setMeasureFailure({ id, failure: r.error }),
      )
      .catch((e: unknown) => setMeasureFailure({ id, failure: notAnswering("The host could not be measured again", e) }))
      .finally(() => setMeasuring(null));
  };

  const none = hosts?.length === 0;
  return (
    <section className="hosts" aria-label="Model hosts">
      <h2>What the app works with</h2>
      <ModelsReady changed={setUpOf(hosts)} canCheck={(hosts ?? []).some((h) => h.models.length > 0)} />
      {listFailure ? <FailureNotice failure={listFailure} /> : null}
      {hosts && !none ? <h3>Model hosts</h3> : null}
      <ul className="host-list">
        {(hosts ?? []).map((h) => {
          const told = h.models.filter((m) => m.does);
          return (
            <li key={h.id} className="host">
              <div className="host-head">
                <span className="host-url">{nameOf(h)}</span>
                {h.reading ? (
                  <span className="host-state muted">Reading…</span>
                ) : (
                  <span className={h.reachable ? "host-state" : "host-state failed"}>{h.reachable ? "Answering" : "Not answering"}</span>
                )}
              </div>
              {h.reachable || h.reading ? null : (
                <span className="host-why" role="group" aria-label={`Why ${h.baseUrl} is not answering`}>
                  {h.problem ? <span className="muted">{h.problem} </span> : null}
                  <button type="button" onClick={load}>
                    Try again
                  </button>
                </span>
              )}
              {told.length > 0 ? (
                <ul className="host-does">
                  {told.map((m) => (
                    <li key={m.name}>{m.does}</li>
                  ))}
                </ul>
              ) : null}
              {h.models.length === 0 && !h.reading && h.reachable ? <span className="muted">No models found</span> : null}
              {measuring?.id === h.id ? <MeasuringStep step={measuring.step} before="Finding its models" /> : null}
              {h.models.some((m) => m.needsMeasuring === true) || measuring?.id === h.id ? (
                <button type="button" className="host-measure" disabled={measuring !== null} onClick={() => measure(h.id)}>
                  {measuring?.id === h.id ? "Measuring…" : "Measure again"}
                </button>
              ) : null}
              {measureFailure?.id === h.id ? <FailureNotice failure={measureFailure.failure} /> : null}
              <label className="host-trust check">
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
              <details className="host-more">
                <summary>Details and settings</summary>
                <p className="muted">
                  <span className="host-server">{h.server}</span>
                  {h.name ? (
                    <>
                      {" at "}
                      <span className="host-address">{h.baseUrl}</span>
                    </>
                  ) : null}
                </p>
                <HostNow state={states.find((s) => s.id === h.id)} onStopped={() => void readStates()} />
                <ul className="host-models">
                  {h.models.map((m) => (
                    <ModelDetail key={m.name} host={h} model={m} onPin={(model, role, on) => pin(h.id, model, role, on)} onEffort={(model, effort) => setEffort(h.id, model, effort)} />
                  ))}
                </ul>
                <HostKey host={h} onHosts={setHosts} />
                {h.canPull ? <HostPull host={h} onPulled={load} /> : null}
                <HostRemove host={h} onHosts={setHosts} />
              </details>
            </li>
          );
        })}
      </ul>
      {hosts ? <AddHost first={none === true} /> : null}
    </section>
  );
}
