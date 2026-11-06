import { useEffect, useState, type FormEvent } from "react";
import { commands, type Failure, type HostView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** The catalogue's problem type for plain HTTP off a private network, which needs the person's yes. */
const PLAIN_HTTP = "models/plain-http-risk";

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

/** The saved model hosts with what each was measured to do, and a form to add one. */
export function Hosts() {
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
    commands
      .listHosts()
      .then((r) => {
        setListFailure(r.status === "ok" ? null : r.error);
        if (r.status === "ok") setHosts(r.data);
      })
      .catch((e: unknown) => setListFailure(notAnswering("The model hosts could not be listed", e)));
  };
  useEffect(load, []);

  // Only a host the person trusts reads Private projects; the core keeps the choice with the host.
  const trust = (id: string, on: boolean) => {
    commands
      .setHostTrust(id, on)
      .then((r) => (r.status === "ok" ? setHosts(r.data) : setListFailure(r.error)))
      .catch((e: unknown) => setListFailure(notAnswering("The host's trust could not be changed", e)));
  };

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
            <span className={h.reachable ? "host-state" : "host-state failed"}>{h.reachable ? "Answering" : "Not answering"}</span>
            <label className="host-trust">
              <input type="checkbox" checked={h.trustedForPrivate} onChange={(e) => trust(h.id, e.target.checked)} />
              Trust with Private projects
            </label>
            <HostKey host={h} onHosts={setHosts} />
            {h.models.length === 0 ? <span className="muted">No models found</span> : null}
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
          <input type="url" value={url} onChange={(e) => setUrl(e.target.value)} placeholder="http://localhost:11434" required />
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
