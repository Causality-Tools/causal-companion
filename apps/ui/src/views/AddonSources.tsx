import { useEffect, useState } from "react";
import { commands, type AddonView_Serialize, type Failure, type InstalledAddonView_Serialize } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;
/** The most characters of a skill's description the model sees until the skill is used (S077). */
const CATALOGUE_CHARS = 60;

/**
 * Add-ons from pinned sources (S074): the person names a folder, a .zip archive with its SHA-256, or a git URL
 * with its commit; the core reads it without running anything, and the install dialog shows every host it can
 * reach, its tools with their classes and its scripts and files, the detail behind "more". Each host is approved
 * here, and the install sends back the hash of exactly what was shown, so an add-on that changed since is not
 * installed. Risky front matter is refused by the core, which says why. A skill whose description is longer than
 * the model sees until it is used asks for a short one, offering its first sentence trimmed (S077).
 */
export function AddonSources() {
  const [installed, setInstalled] = useState<InstalledAddonView_Serialize[] | null>(null);
  const [given, setGiven] = useState("");
  const [shown, setShown] = useState<AddonView_Serialize | null>(null);
  const [approved, setApproved] = useState<string[]>([]);
  const [short, setShort] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    commands
      .addons()
      .then((r) => (r.status === "ok" ? setInstalled(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The add-ons could not be listed", e)));
  }, []);
  const look = () => {
    setFailure(null);
    setShown(null);
    setApproved([]);
    setBusy(true);
    commands
      .inspectAddon(given)
      .then((r) => {
        if (r.status === "error") return setFailure(r.error);
        setShown(r.data);
        setShort(r.data.offered ?? "");
      })
      .catch((e: unknown) => setFailure(notAnswering("The add-on could not be read", e)))
      .finally(() => setBusy(false));
  };
  const install = (addon: AddonView_Serialize) => {
    setFailure(null);
    setBusy(true);
    commands
      .installAddon(addon.given, addon.content, approved, addon.offered != null ? short.trim() : null)
      .then((r) => {
        if (r.status === "error") return setFailure(r.error);
        setInstalled(r.data);
        setShown(null);
        setGiven("");
      })
      .catch((e: unknown) => setFailure(notAnswering("The add-on could not be installed", e)))
      .finally(() => setBusy(false));
  };
  const allApproved = (a: AddonView_Serialize) => a.hosts.every((h) => approved.includes(h));
  const shortFits = (a: AddonView_Serialize) =>
    a.offered == null || (short.trim().length > 0 && [...short.trim()].length <= CATALOGUE_CHARS);
  return (
    <section className="settings-section" aria-label="Add-ons from a pinned source">
      <h3>Add-ons from a pinned source</h3>
      <p className="muted small">
        An MCP server or a skill, from a folder, a .zip archive with its SHA-256, or a git URL with its commit. Nothing
        updates on its own: a new version is installed and approved again.
      </p>
      {installed && installed.length > 0 ? (
        <ul className="addons" aria-label="Installed add-ons">
          {installed.map((a) => (
            <li key={`${a.name}/${a.pin}`}>
              {a.name}
              {a.version ? ` ${a.version}` : ""} <span className="muted small">
                {a.what}, {plural(a.tools, "tool", "tools")}, {plural(a.files, "file", "files")}
                {a.hosts.length ? `, reaching ${a.hosts.join(", ")}` : ""} · {a.pin}
              </span>
            </li>
          ))}
        </ul>
      ) : installed ? (
        <p className="muted small">None installed.</p>
      ) : null}
      <form
        aria-label="Add an add-on"
        onSubmit={(e) => {
          e.preventDefault();
          look();
        }}
      >
        <label>
          Source
          <input
            autoComplete="off"
            placeholder="A folder, archive.zip#sha256:…, or git+https://…#commit"
            value={given}
            onChange={(e) => setGiven(e.target.value)}
            required
          />
        </label>
        <button type="submit" disabled={busy}>
          Look at it
        </button>
      </form>
      {shown ? (
        <div role="dialog" aria-label={`Install ${shown.name}`} className="addon-install">
          <h4>
            {shown.name}
            {shown.version ? ` ${shown.version}` : ""}
          </h4>
          <p className="small">
            {shown.what}, from {shown.source}. Nothing in it was run.
          </p>
          {shown.description ? <p className="small">{shown.description}</p> : null}
          {shown.catalogue ? (
            <p className="muted small">
              Until it is used, the model sees only: {shown.name}: {shown.catalogue}
            </p>
          ) : null}
          {shown.offered != null ? (
            <label>
              What the model sees until it is used, at most {CATALOGUE_CHARS} characters
              <input
                autoComplete="off"
                maxLength={CATALOGUE_CHARS}
                value={short}
                onChange={(e) => setShort(e.target.value)}
                required
              />
            </label>
          ) : null}
          <fieldset>
            <legend>
              {shown.hosts.length ? `It can reach ${plural(shown.hosts.length, "host", "hosts")}; approve each` : "It reaches no host"}
            </legend>
            {shown.hosts.map((h) => (
              <label className="check" key={h}>
                <input
                  type="checkbox"
                  checked={approved.includes(h)}
                  onChange={(c) => setApproved((was) => (c.target.checked ? [...was, h] : was.filter((x) => x !== h)))}
                />
                {h}
              </label>
            ))}
          </fieldset>
          <p className="small">{shown.tools.length ? "Its tools:" : "It offers no tool of its own."}</p>
          {shown.tools.length ? (
            <ul aria-label="Its tools">
              {shown.tools.map((t) => (
                <li key={t.name}>
                  {t.name} <span className="muted small">
                    class ({t.class}): {t.asks}
                    {t.description ? `. ${t.description}` : ""}
                  </span>
                </li>
              ))}
            </ul>
          ) : null}
          <p className="small">
            {plural(shown.scripts.length, "script", "scripts")} and {plural(shown.files.length, "file", "files")}.
          </p>
          <details>
            <summary>More</summary>
            <p className="small">Scripts: {shown.scripts.length ? shown.scripts.join(", ") : "none"}</p>
            <ul aria-label="Its files" className="small">
              {shown.files.map((f) => (
                <li key={f}>{f}</li>
              ))}
            </ul>
            {shown.notHonoured.length ? (
              <p className="muted small">
                Never honoured here: {shown.notHonoured.join(", ")}. Nothing runs on its own, and every call asks.
              </p>
            ) : null}
            {shown.notUsed.length ? (
              <p className="muted small">
                Not used here: {shown.notUsed.join(", ")}. Every call still asks as its class says.
              </p>
            ) : null}
            <p className="muted small">The SHA-256 of its files: {shown.content}</p>
          </details>
          <div className="form-buttons">
            <button type="button" disabled={busy || !allApproved(shown) || !shortFits(shown)} onClick={() => install(shown)}>
              Install
            </button>
            <button type="button" onClick={() => setShown(null)}>
              Cancel
            </button>
          </div>
        </div>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
