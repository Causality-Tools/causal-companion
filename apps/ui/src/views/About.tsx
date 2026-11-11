import { useEffect, useState } from "react";
import { commands, type FontLicenceView } from "../bindings";
import { Updates } from "./Updates";

/**
 * Settings › About (S090): the app's name and version, its updates (S112), then each font the Word editor ships
 * with its licence.
 */
export function About() {
  const [app, setApp] = useState<string | null>(null);
  const [fonts, setFonts] = useState<FontLicenceView[]>([]);
  useEffect(() => {
    commands
      .appInfo()
      .then((i) => setApp(`${i.name} ${i.version}`))
      .catch(() => undefined);
    commands
      .fontLicences()
      .then(setFonts)
      .catch(() => undefined);
  }, []);
  return (
    <section className="settings-section about" aria-label="About">
      <h3>About</h3>
      {app ? <p>{app}, Apache-2.0.</p> : null}
      <Updates />
      <p className="muted">The Word editor's fonts, each under its own licence:</p>
      <ul className="font-licences">
        {fonts.map((f) => (
          <li key={f.font}>
            <details>
              <summary>
                {f.font}: {f.licence}
              </summary>
              <pre className="licence-text">{f.text}</pre>
            </details>
          </li>
        ))}
      </ul>
    </section>
  );
}
