import { useEffect, useState } from "react";
import { commands } from "../bindings";

/**
 * Settings › Sandbox (S063): whether the macOS sandbox, which every add-on and project command runs in,
 * passed its check this session; where it failed, they are installed but off, and the core says why.
 * View state only.
 */
export function Sandbox() {
  const [off, setOff] = useState<string | null | undefined>(undefined);
  useEffect(() => {
    commands
      .sandboxOff()
      .then((r) => setOff(r.status === "ok" ? r.data : r.error.message))
      .catch(() => setOff("The sandbox's state could not be read."));
  }, []);
  return (
    <section className="settings-section sandbox" aria-label="Sandbox">
      <h3>Sandbox</h3>
      {off === undefined ? null : off === null ? (
        <p>Add-ons and project commands run in the macOS sandbox, which passed its check this session.</p>
      ) : (
        <p className="sandbox-off" role="status">
          {off}
        </p>
      )}
    </section>
  );
}
