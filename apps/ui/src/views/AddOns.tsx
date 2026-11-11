import { useEffect, useState } from "react";
import { commands, type AddOnModuleView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * Settings › Add-ons (S116, S117): every module the app carries or the person added to the data folder,
 * its version and tier; one installed but off (a tier X module, until its sandbox is proven), with the
 * core's words for why; and, where the core's validator refused one, that it never loads and every
 * problem it found, each naming its field. A module is switched on per project, in the project's
 * settings. View state only.
 */
export function AddOns() {
  const [modules, setModules] = useState<AddOnModuleView[] | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  useEffect(() => {
    commands
      .addOnModules()
      .then((r) => {
        if (r.status === "ok") setModules(r.data);
        else setFailure(r.error);
      })
      .catch((e: unknown) => setFailure(notAnswering("The add-ons could not be listed", e)));
  }, []);
  return (
    <section className="settings-section add-ons" aria-label="Add-ons">
      <h3>Add-ons</h3>
      {failure ? <FailureNotice failure={failure} /> : null}
      {modules === null ? null : modules.length === 0 ? (
        <p className="muted">The app carries no module.</p>
      ) : (
        <ul className="module-list">
          {modules.map((m) => (
            <li key={m.name} aria-label={m.title || m.name}>
              <p>
                <strong>{m.title || m.name}</strong>
                {m.version ? ` ${m.version}` : ""}
                {m.tier ? `, tier ${m.tier}` : ""}
                {m.added ? ", added to the data folder" : ""}
                {m.refused.length === 0 && !m.off ? ": ready to switch on in a project." : ""}
              </p>
              {m.about ? <p className="muted">{m.about}</p> : null}
              {m.off && m.refused.length === 0 ? (
                <p role="status" className="module-off">
                  Installed but off. {m.off}
                </p>
              ) : null}
              {m.refused.length > 0 ? (
                <div role="status" className="module-refused">
                  <p>
                    Refused, so it never loads: the manifest has {m.refused.length}{" "}
                    {m.refused.length === 1 ? "problem" : "problems"}.
                  </p>
                  <ul>
                    {m.refused.map((why) => (
                      <li key={why}>{why}</li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
