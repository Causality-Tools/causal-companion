import { useEffect, useState } from "react";
import { commands, type Failure, type ProfileView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

type Reply = { status: "ok"; data: ProfileView } | { status: "error"; error: Failure };

/**
 * About you (S104): the person's profile, how they like work done. Each typed preference with the values it
 * may hold, theirs to choose or clear; the preferences kept in their own words, each with Remove; and the
 * Keep learning switch, which pauses remembering from what they say in a chat. The core keeps the profile,
 * the switch and every word; view state only.
 */
export function AboutYou() {
  const [profile, setProfile] = useState<ProfileView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    commands
      .profile()
      .then((r) => (r.status === "ok" ? setProfile(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("What is remembered about you could not be read", e)));
  }, []);

  const change = (call: Promise<Reply>, problem: string) => {
    setBusy(true);
    setFailure(null);
    call
      .then((r) => (r.status === "ok" ? setProfile(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering(problem, e)))
      .finally(() => setBusy(false));
  };

  return (
    <section className="settings-section about-you" aria-label="About you">
      <h3>About you</h3>
      {profile ? (
        <>
          <p className="muted small">{profile.note}</p>
          <label className="keep-learning">
            <input
              type="checkbox"
              checked={profile.learning}
              disabled={busy}
              onChange={(e) =>
                change(commands.keepLearning(e.target.checked), "Keep learning could not be changed; nothing changed")
              }
            />
            Keep learning
          </label>
          <ul className="profile-fields" aria-label="Your preferences">
            {profile.fields.map((f) => (
              <li key={f.key}>
                <label>
                  <span>{f.label}</span>
                  <select
                    value={f.value ?? ""}
                    disabled={busy}
                    onChange={(e) =>
                      change(
                        commands.setPreference(f.key, e.target.value === "" ? null : e.target.value),
                        "The preference could not be changed; nothing changed",
                      )
                    }
                  >
                    <option value="">No preference</option>
                    {f.options.map((o) => (
                      <option key={o.key} value={o.key}>
                        {o.label}
                      </option>
                    ))}
                  </select>
                </label>
              </li>
            ))}
          </ul>
          <p className="muted small">{profile.room}</p>
          {profile.notes.length > 0 ? (
            <ul className="change-list" aria-label="In your own words">
              {profile.notes.map((n) => (
                <li key={n.id} className="change">
                  <span>{n.text}</span>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() =>
                      change(commands.forgetPreference(n.id), "The preference could not be removed; nothing changed")
                    }
                  >
                    Remove
                  </button>
                </li>
              ))}
            </ul>
          ) : null}
        </>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
