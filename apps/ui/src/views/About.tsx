import { useEffect, useState } from "react";
import { commands, type NoticeGroupView } from "../bindings";
import { Updates } from "./Updates";

/**
 * Settings › About (S090): the app's name and version, its updates (S112), then what it ships that is not its
 * own, each with its licence (S302): the core's list, in its words and order, drawn as given.
 */
export function About() {
  const [app, setApp] = useState<string | null>(null);
  const [groups, setGroups] = useState<NoticeGroupView[]>([]);
  useEffect(() => {
    commands
      .appInfo()
      .then((i) => setApp(`${i.name} ${i.version}`))
      .catch(() => undefined);
    commands
      .notices()
      .then(setGroups)
      .catch(() => undefined);
  }, []);
  return (
    <section className="settings-section about" aria-label="About">
      <h3>About</h3>
      {app ? <p>{app}, Apache-2.0.</p> : null}
      <Updates />
      {groups.map((g) => (
        <div key={g.heading} className="notice-group">
          <p className="muted">{g.heading}:</p>
          <ul className="font-licences">
            {g.notices.map((n) => (
              <li key={n.name}>
                <details>
                  <summary>
                    {n.name}: {n.licence}
                    {n.copyright ? <span className="notice-copyright">{n.copyright}</span> : null}
                  </summary>
                  <pre className="licence-text">{n.text}</pre>
                </details>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </section>
  );
}
