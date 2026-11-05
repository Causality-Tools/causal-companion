import { useEffect, useState, type FormEvent } from "react";
import { commands, type Failure, type HostView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** The catalogue's problem type for plain HTTP off a private network, which needs the person's yes. */
const PLAIN_HTTP = "models/plain-http-risk";
/** How the core words a model whose measurement failed, in its abilities. */
const NOT_MEASURED = "not measured";

/** The saved model hosts with what each was measured to do, and a form to add one. */
export function Hosts() {
  const [hosts, setHosts] = useState<HostView[] | null>(null);
  const [listFailure, setListFailure] = useState<Failure | null>(null);
  const [url, setUrl] = useState("");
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
      .addHost(url, plainYes)
      .then((r) => {
        if (r.status === "error") return setAddFailure(r.error);
        setUrl("");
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
            <span className={h.reachable ? "host-state" : "host-state failed"}>{h.reachable ? "Answering" : "Not answering"}</span>
            <label className="host-trust">
              <input type="checkbox" checked={h.trustedForPrivate} onChange={(e) => trust(h.id, e.target.checked)} />
              Trust with Private projects
            </label>
            {h.models.length === 0 ? <span className="muted">No models found</span> : null}
            <ul className="host-models">
              {h.models.map((m) => (
                <li key={m.name}>
                  <strong>{m.name}</strong>
                  {m.roles.length > 0 ? <span> · {m.roles.join(", ")}</span> : null}
                  {m.abilities.length > 0 ? <span className="muted"> · {m.abilities.join(", ")}</span> : null}
                </li>
              ))}
            </ul>
            {h.models.some((m) => m.abilities.some((a) => a.startsWith(NOT_MEASURED))) || measuring === h.id ? (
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
