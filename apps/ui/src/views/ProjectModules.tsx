import { useEffect, useState } from "react";
import { commands, type Failure, type ModuleView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * The modules a project may switch on (S139), each saying what it is for. One on is the Main pack, at most
 * one, and the others Also used (S118): the first switched on is the Main pack, and another can be made it.
 * A module changes how the next map reads the folder, so none is switched while a map runs: the core would
 * hold the switch until the map ended. View state only.
 */
export function ProjectModules({ project, mapping }: { project: string; mapping: boolean }) {
  const [modules, setModules] = useState<ModuleView[] | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [said, setSaid] = useState<string | null>(null);
  const [switching, setSwitching] = useState(false);

  useEffect(() => {
    commands
      .projectModules(project)
      .then((r) => {
        if (r.status === "ok") setModules(r.data);
        else setFailure(r.error);
      })
      .catch((e: unknown) => setFailure(notAnswering("The modules could not be listed", e)));
  }, [project]);

  const flip = (m: ModuleView) => {
    setSwitching(true);
    setSaid(null);
    commands
      .setProjectModule(project, m.name, !m.on)
      .then((r) => {
        if (r.status === "ok") {
          setModules(r.data);
          setFailure(null);
          setSaid(
            m.on
              ? `${m.title} is off. The next map reads every document again without it.`
              : `${m.title} is on. The next map reads every document again with it.`,
          );
        } else setFailure(r.error);
      })
      .catch((e: unknown) => setFailure(notAnswering("The module could not be switched", e)))
      .finally(() => setSwitching(false));
  };

  const makeMain = (m: ModuleView) => {
    setSwitching(true);
    setSaid(null);
    commands
      .setMainModule(project, m.name)
      .then((r) => {
        if (r.status === "ok") {
          setModules(r.data);
          setFailure(null);
          setSaid(`${m.title} is the Main pack.`);
        } else setFailure(r.error);
      })
      .catch((e: unknown) => setFailure(notAnswering("The Main pack could not be changed", e)))
      .finally(() => setSwitching(false));
  };

  if (modules === null) return failure ? <FailureNotice failure={failure} /> : null;
  if (modules.length === 0) return null;
  const on = modules.filter((m) => m.on).length;
  const main = modules.find((m) => m.on && m.primary);
  return (
    <details className="modules">
      <summary>Modules: {on === 0 ? "none on" : `${on} on`}</summary>
      {on > 0 ? (
        <p className="muted">
          {main ? `Main pack: ${main.title}.` : "No Main pack: the general perspective is the default."}
        </p>
      ) : null}
      <ul className="module-list">
        {modules.map((m) => (
          <li key={m.name}>
            <label>
              <input type="checkbox" checked={m.on} disabled={mapping || switching} onChange={() => flip(m)} /> {m.title}
            </label>
            {m.on ? <span className="pack-role">{m.primary ? "Main pack" : "Also used"}</span> : null}
            {m.on && !m.primary ? (
              <button type="button" className="pack-main" disabled={mapping || switching} onClick={() => makeMain(m)}>
                Make it the Main pack
              </button>
            ) : null}
            <p className="muted">{m.about}</p>
          </li>
        ))}
      </ul>
      {mapping ? <p className="muted">A module can be switched once the map running now has finished.</p> : null}
      {said ? <p role="status">{said}</p> : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </details>
  );
}
