import { useEffect, useState } from "react";
import { commands, type Failure, type SearchEngineView, type SearchEnginesView_Serialize } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

type Asked = Promise<{ status: "ok"; data: SearchEnginesView_Serialize } | { status: "error"; error: Failure }>;

/**
 * The search engines the web is researched on, in Settings (S079): the core lists them with each one's state
 * in words, keeps the person's choices, and keeps Brave's API key in the keychain. The key goes to the core
 * and is never shown again; a scraped engine is listed, off and labelled, with no switch.
 */
export function SearchEngines() {
  const [listed, setListed] = useState<SearchEnginesView_Serialize | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [key, setKey] = useState("");
  const [address, setAddress] = useState("");
  const take = (what: string, asked: Asked, then?: () => void) => {
    setFailure(null);
    asked
      .then((r) => {
        if (r.status === "error") return setFailure(r.error);
        setListed(r.data);
        then?.();
      })
      .catch((e: unknown) => setFailure(notAnswering(what, e)));
  };
  useEffect(() => {
    take("The search engines could not be read", commands.searchEngines());
  }, []);
  const line = (e: SearchEngineView) => (
    <li key={e.id}>
      {e.scraped || e.id === "searxng" ? (
        <span>{e.name}</span>
      ) : (
        <label className="check">
          <input
            type="checkbox"
            checked={e.on}
            onChange={(c) => take(`${e.name} could not be switched`, commands.setSearchEngine(e.id, c.target.checked))}
          />
          {e.name}
        </label>
      )}{" "}
      <span className="muted small">{e.words}</span>
    </li>
  );
  return (
    <section className="settings-section" aria-label="Search engines">
      <h3>Search engines</h3>
      {listed ? (
        <>
          <p className="muted small">
            Used only while Web search is on, and each search asks first. Every query is in the record of what leaves this
            computer.
          </p>
          <ul className="search-engines">{listed.engines.map(line)}</ul>
          <form
            aria-label="Brave Search API key"
            onSubmit={(e) => {
              e.preventDefault();
              take("The API key could not be kept", commands.setSearchKey(key), () => setKey(""));
            }}
          >
            <label>
              Brave Search API key {listed.hasBraveKey ? <span className="muted">(set, kept in the keychain)</span> : null}
              <input type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} required />
            </label>
            <button type="submit">{listed.hasBraveKey ? "Change key" : "Save key"}</button>
            {listed.hasBraveKey ? (
              <button type="button" onClick={() => take("The API key could not be removed", commands.setSearchKey(null))}>
                Remove key
              </button>
            ) : null}
          </form>
          {listed.keyNote ? <p className="muted small">{listed.keyNote}</p> : null}
          <form
            aria-label="SearXNG instance"
            onSubmit={(e) => {
              e.preventDefault();
              take("The address could not be kept", commands.setSearxng(address), () => setAddress(""));
            }}
          >
            <label>
              Address of a SearXNG instance you run {listed.searxng ? <span className="muted">({listed.searxng})</span> : null}
              <input type="url" autoComplete="off" value={address} onChange={(e) => setAddress(e.target.value)} required />
            </label>
            <button type="submit">{listed.searxng ? "Change address" : "Use this instance"}</button>
            {listed.searxng ? (
              <button type="button" onClick={() => take("The address could not be forgotten", commands.setSearxng(null))}>
                Stop using it
              </button>
            ) : null}
          </form>
        </>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
