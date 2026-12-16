import { useEffect, useState } from "react";
import { commands, type HelpSectionView } from "../bindings";

/** Settings › Help (S429): how to start and what to do when something fails, in the core's words and order,
 * drawn as given. It comes with the app and opens no page elsewhere. */
export function Help() {
  const [sections, setSections] = useState<HelpSectionView[]>([]);
  useEffect(() => {
    commands
      .help()
      .then(setSections)
      .catch(() => undefined);
  }, []);
  return (
    <div className="help">
      {sections.map((s) => (
        <section key={s.heading} className="settings-section" aria-label={s.heading}>
          <h3>{s.heading}</h3>
          {s.lines.map((l) => (
            <p key={l}>{l}</p>
          ))}
        </section>
      ))}
    </div>
  );
}
