import { useEffect, useState } from "react";
import { commands, type Failure, type KeyProtectionView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * Settings › Security (S106): what protects the key the person's data is encrypted under. Where no secure
 * hardware key wraps it, the shell's words say what protects it instead, marked as a notice. View state only.
 */
export function Security() {
  const [view, setView] = useState<KeyProtectionView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  useEffect(() => {
    commands
      .keyProtection()
      .then((r) => (r.status === "ok" ? setView(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("What protects your data's key could not be read", e)));
  }, []);
  return (
    <section className="settings-section security" aria-label="Security">
      <h3>Security</h3>
      {view ? (
        view.hardware ? (
          <p>{view.words}</p>
        ) : (
          <p className="key-protection-notice" role="status">
            {view.words}
          </p>
        )
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
